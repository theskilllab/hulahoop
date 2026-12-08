//! Moving an ended run's events out of `run_events` into its folder, and
//! reading them back from wherever they are. The file format is
//! `event_archive.rs`; the order of the move is `engine/event_archive.rs`.

use super::reports::RunEvent;
use super::RunService;
use crate::event_archive;
use crate::event_archive::StoredEvent;
use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDateTime, Utc};
use sqlx::SqliteConnection;
use std::path::PathBuf;
use tokio::task;
use uuid::Uuid;

/// Where a run's events are: its folder, and whether they have moved there.
struct Whereabouts {
    artifact_dir: PathBuf,
    archived: bool,
}

/// An ended run whose events have not moved yet.
#[derive(Debug, sqlx::FromRow)]
pub struct Unarchived {
    pub id: Uuid,
    pub artifact_dir: String,
}

impl RunService<'_> {
    /// Up to `limit` runs that ended before `cutoff` and still keep their
    /// events in the table, oldest first.
    pub async fn ended_unarchived(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<Unarchived>> {
        Ok(sqlx::query_as(
            "select id, artifact_dir from runs
             where events_archived_at is null and status not in ('queued', 'running')
               and coalesce(finished_at, created_at) < ?
             order by created_at limit ?",
        )
        .bind(cutoff)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Up to `limit` of a run's stored events after `after_seq`, in order.
    pub async fn events_page(
        &self,
        id: Uuid,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<StoredEvent>> {
        Ok(sqlx::query_as(
            "select id, seq, kind, payload, created_at from run_events
             where run_id = ? and seq > ? order by seq limit ?",
        )
        .bind(id)
        .bind(after_seq)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Runs marked as moved that still have rows: a move cut off between the
    /// mark and the last delete.
    pub async fn archived_with_rows(&self) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select r.id from runs r where r.events_archived_at is not null
             and exists (select 1 from run_events e where e.run_id = r.id)",
        )
        .fetch_all(&self.db.pool)
        .await?)
    }

    async fn whereabouts(&self, id: Uuid) -> Result<Option<Whereabouts>> {
        let row: Option<(String, Option<String>)> =
            sqlx::query_as("select artifact_dir, events_archived_at from runs where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?;
        Ok(row.map(|(dir, archived)| Whereabouts {
            artifact_dir: PathBuf::from(dir),
            archived: archived.is_some(),
        }))
    }

    /// The run's events from its archive file when they have moved there,
    /// else `None`. A reader asks after reading the table: the mark is set
    /// before the first row is deleted, so a run moved meanwhile, or partly
    /// deleted, is then read whole from its file.
    pub(super) async fn archived_events(&self, id: Uuid) -> Result<Option<Vec<StoredEvent>>> {
        match self.whereabouts(id).await? {
            Some(place) if place.archived => Ok(Some(read_file(place.artifact_dir).await?)),
            _ => Ok(None),
        }
    }
}

/// Marks a run's events as moved. Through a connection of the move's own, so
/// the write is not announced to every watcher.
pub async fn mark_events_archived(conn: &mut SqliteConnection, id: Uuid) -> Result<()> {
    sqlx::query("update runs set events_archived_at = ? where id = ?")
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes up to `limit` of a run's rows; how many went.
pub async fn delete_events_batch(conn: &mut SqliteConnection, id: Uuid, limit: i64) -> Result<u64> {
    let done = sqlx::query(
        "delete from run_events where rowid in
         (select rowid from run_events where run_id = ? limit ?)",
    )
    .bind(id)
    .bind(limit)
    .execute(conn)
    .await?;
    Ok(done.rows_affected())
}

async fn read_file(dir: PathBuf) -> Result<Vec<StoredEvent>> {
    let shown = dir.display().to_string();
    task::spawn_blocking(move || event_archive::read(&dir))
        .await?
        .with_context(|| format!("reading the events archived in {shown}"))
}

/// An archived event as `runEvents` returns it.
pub(super) fn to_run_event(run_id: Uuid, event: StoredEvent) -> RunEvent {
    RunEvent {
        id: event.id,
        run_id,
        seq: event.seq,
        kind: event.kind,
        payload: event.payload,
        created_at: parse_stored_time(&event.created_at),
    }
}

/// A stored timestamp, read as sqlx reads one from the column: RFC 3339, or
/// SQLite's own `YYYY-MM-DD HH:MM:SS` taken as UTC.
fn parse_stored_time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .map(|time| time.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").map(|time| time.and_utc())
        })
        .unwrap_or_default()
}
