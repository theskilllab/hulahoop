//! Moving ended runs' events out of the database, and shrinking the file
//! afterwards. One loop serves new runs and old ones alike: it does not hook
//! the several places a run ends, so none of them can be missed.

use super::Engine;
use crate::event_archive;
use crate::event_archive::Writer;
use crate::services::runs::{delete_events_batch, mark_events_archived, Unarchived};
use crate::services::storage;
use crate::services::{RunService, StorageService};
use anyhow::Result;
use chrono::{DateTime, Duration as Span, Utc};
use hulahoop_core::EVENT_ARCHIVE_GRACE_SECS;
use sqlx::SqliteConnection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::{task, time};
use uuid::Uuid;

/// Rows read, and deleted, at a time.
const BATCH: i64 = 2000;
/// The pause after a run moved, so the move never crowds out requests.
const AFTER_A_MOVE: Duration = Duration::from_millis(250);
/// The pause when nothing is left to move, or after an error.
const IDLE: Duration = Duration::from_secs(60);
/// The file is shrunk only once this much of it is free pages; below it the
/// pages are simply reused by the next runs.
const RECLAIM_MIN_FREE_BYTES: u64 = 64 * 1024 * 1024;

impl Engine {
    /// The background loop spawned at start: finish a move a crash cut off,
    /// then move ended runs one at a time, and shrink the file when idle.
    pub async fn event_archive_loop(self: Arc<Self>) {
        if let Err(error) = self.finish_interrupted().await {
            tracing::warn!(%error, "finishing an interrupted move of run events failed");
        }
        loop {
            let cutoff = Utc::now() - Span::seconds(EVENT_ARCHIVE_GRACE_SECS);
            let pause = match self.archive_step(cutoff).await {
                Ok(Some(_)) => AFTER_A_MOVE,
                Ok(None) => {
                    if let Err(error) = self.reclaim(RECLAIM_MIN_FREE_BYTES).await {
                        tracing::warn!(%error, "shrinking the database failed; trying again later");
                    }
                    IDLE
                }
                Err(error) => {
                    tracing::warn!(%error, "moving a run's events failed");
                    IDLE
                }
            };
            time::sleep(pause).await;
        }
    }

    /// Deletes the rows left behind by runs already marked as moved: a crash
    /// between the mark and the last delete. Returns how many rows went.
    pub async fn finish_interrupted(&self) -> Result<u64> {
        let runs = RunService::new(&self.db).archived_with_rows().await?;
        if runs.is_empty() {
            return Ok(0);
        }
        let mut conn = self.db.quiet_connection().await?;
        let mut deleted = 0;
        for run in runs {
            deleted += delete_all(&mut conn, run).await?;
        }
        Ok(deleted)
    }

    /// Moves the oldest run that ended before `cutoff` and still keeps its
    /// events in the table; its id, or `None` when no run is left. A run
    /// whose folder cannot be written is logged, skipped for the life of the
    /// process, and the next run is moved instead.
    pub async fn archive_step(&self, cutoff: DateTime<Utc>) -> Result<Option<Uuid>> {
        loop {
            let Some(run) = self.next_to_archive(cutoff).await? else {
                return Ok(None);
            };
            let dir = PathBuf::from(&run.artifact_dir);
            if let Err(error) = self.write_archive(run.id, &dir).await {
                tracing::warn!(run = %run.id, %error, "cannot archive this run's events; skipping it");
                self.lock_archive_skips().insert(run.id);
                continue;
            }
            let mut conn = self.db.quiet_connection().await?;
            mark_events_archived(&mut conn, run.id).await?;
            delete_all(&mut conn, run.id).await?;
            compress_log(run.id, dir).await;
            return Ok(Some(run.id));
        }
    }

    /// Shrinks the database file when no run is left to move and at least
    /// `min_free_bytes`, and at least as much as is in use, is free pages.
    /// The last condition bounds the extra disk the vacuum needs to less than
    /// the file's own size. `true` when it ran.
    pub async fn reclaim(&self, min_free_bytes: u64) -> Result<bool> {
        let cutoff = Utc::now() - Span::seconds(EVENT_ARCHIVE_GRACE_SECS);
        if self.next_to_archive(cutoff).await?.is_some() {
            return Ok(false);
        }
        let storage = StorageService::new(&self.db);
        let before = storage.sizes().await?;
        if before.free < min_free_bytes || before.free < before.used {
            return Ok(false);
        }
        let mut conn = self.db.quiet_connection().await?;
        storage::vacuum(&mut conn).await?;
        storage::truncate_wal(&mut conn).await?;
        let after = storage.sizes().await?;
        tracing::info!(
            free_before = before.free,
            used_before = before.used,
            free_after = after.free,
            used_after = after.used,
            "shrank the database"
        );
        Ok(true)
    }

    /// The skip set. A panic while it was held cannot leave it half-written
    /// (an insert is all it ever sees), so a poisoned lock is used as is.
    fn lock_archive_skips(&self) -> MutexGuard<'_, HashSet<Uuid>> {
        self.archive_skips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn next_to_archive(&self, cutoff: DateTime<Utc>) -> Result<Option<Unarchived>> {
        let skipped = self.lock_archive_skips().clone();
        let candidates = RunService::new(&self.db)
            .ended_unarchived(cutoff, skipped.len() as i64 + 1)
            .await?;
        Ok(candidates
            .into_iter()
            .find(|run| !skipped.contains(&run.id)))
    }

    /// Writes the run's events to its archive file, a page at a time. A run
    /// with no events gets no file.
    async fn write_archive(&self, run: Uuid, dir: &Path) -> Result<()> {
        let runs = RunService::new(&self.db);
        let mut page = runs.events_page(run, 0, BATCH).await?;
        if page.is_empty() {
            return Ok(());
        }
        let dir = dir.to_path_buf();
        let mut writer = task::spawn_blocking(move || Writer::create(&dir)).await??;
        while let Some(last) = page.last().map(|event| event.seq) {
            writer = task::spawn_blocking(move || writer.write(&page).map(|()| writer)).await??;
            page = runs.events_page(run, last, BATCH).await?;
        }
        task::spawn_blocking(move || writer.finish()).await??;
        Ok(())
    }
}

/// Deletes all of a run's rows, a batch at a time, yielding between batches
/// so writers waiting on the database get their turn.
async fn delete_all(conn: &mut SqliteConnection, run: Uuid) -> Result<u64> {
    let mut deleted = 0;
    loop {
        let gone = delete_events_batch(conn, run, BATCH).await?;
        deleted += gone;
        if gone == 0 {
            return Ok(deleted);
        }
        task::yield_now().await;
    }
}

/// Compresses the run's log. The run is already marked, so a failure is
/// logged and not retried: the plain file simply stays.
async fn compress_log(run: Uuid, dir: PathBuf) {
    let error = match task::spawn_blocking(move || event_archive::compress_log(&dir)).await {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(error) => error.to_string(),
    };
    tracing::warn!(%run, %error, "compressing the run's log failed");
}
