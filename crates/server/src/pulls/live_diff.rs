//! The working diff of a live run: stored as the runner reports it and streamed to whoever watches.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use futures::stream;
use tokio::fs;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio::time;
use uuid::Uuid;

use super::RunDiff;
use crate::db;
use crate::engine::Engine;
use crate::services::RunService;

impl Engine {
    /// Stores a working diff the runner reported for a live run and tells
    /// whoever is watching. A report for a run that already finished is
    /// dropped: its final diff has been published and nothing follows it.
    pub async fn record_live_diff(&self, run_id: Uuid, patch: &str) -> Result<()> {
        let run = RunService::new(&self.db).get(run_id).await?;
        if !run.status_enum().is_live() {
            return Ok(());
        }
        let dir = Path::new(&run.artifact_dir);
        fs::create_dir_all(dir).await?;
        fs::write(dir.join("live.diff.patch"), patch).await?;
        self.publish_diff(run_id);
        Ok(())
    }

    /// Tells every watcher of a run that its diff changed or that it ended.
    /// Only the run's id travels: each watcher reads the diff itself, so the
    /// channel holds no patches and a watcher that fell behind loses nothing.
    /// Every path that ends a run calls this. Nobody watching is fine.
    pub fn publish_diff(&self, run_id: Uuid) {
        let _ = self.diffs.send(run_id);
    }

    /// The diff a watcher starts from: the latest working diff while the run
    /// is live, the final one once it finished. A run that ended without one
    /// (cancelled, declared dead) keeps showing its last working diff.
    pub async fn current_diff(&self, run_id: Uuid) -> Result<RunDiff> {
        let run = RunService::new(&self.db).get(run_id).await?;
        let live = run.status_enum().is_live();
        let dir = Path::new(&run.artifact_dir);
        let mut file = dir.join(if live {
            "live.diff.patch"
        } else {
            "diff.patch"
        });
        if !live && !fs::try_exists(&file).await.unwrap_or(false) {
            file = dir.join("live.diff.patch");
        }
        let patch = fs::read_to_string(&file).await.unwrap_or_default();
        let updated_at = fs::metadata(&file)
            .await
            .and_then(|meta| meta.modified())
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|_| Utc::now());
        Ok(RunDiff {
            run_id,
            sha: db::sha256_hex(patch.as_bytes()),
            patch,
            live,
            updated_at,
        })
    }

    /// Every diff of one run from now on: the current one first, then each
    /// change, ending after the final one. The run's status is also read on a
    /// slow clock, so a watcher ends even if a run-ending path never said so.
    pub async fn watch_diff(
        self: &Arc<Self>,
        run_id: Uuid,
    ) -> Result<impl futures::Stream<Item = RunDiff> + Send + 'static> {
        // Subscribe before reading, so a change between the two is not lost.
        let receiver = self.diffs.subscribe();
        let current = self.current_diff(run_id).await?;
        let state = WatchState {
            engine: self.clone(),
            first: Some(current.clone()),
            receiver,
            last_sha: current.sha,
            done: false,
        };
        Ok(stream::unfold(state, move |mut state| async move {
            if state.done {
                return None;
            }
            if let Some(first) = state.first.take() {
                state.done = !first.live;
                return Some((first, state));
            }
            loop {
                let look = tokio::select! {
                    signal = state.receiver.recv() => match signal {
                        Ok(id) => id == run_id,
                        // Fell behind: what was missed is on disk.
                        Err(RecvError::Lagged(_)) => true,
                        Err(RecvError::Closed) => return None,
                    },
                    _ = time::sleep(WATCH_BACKSTOP) => true,
                };
                if !look {
                    continue;
                }
                let Ok(diff) = state.engine.current_diff(run_id).await else {
                    return None;
                };
                if diff.live && diff.sha == state.last_sha {
                    continue;
                }
                state.last_sha = diff.sha.clone();
                state.done = !diff.live;
                return Some((diff, state));
            }
        }))
    }
}

/// How often a diff watcher checks the run itself, whatever it was told.
const WATCH_BACKSTOP: Duration = Duration::from_secs(30);

struct WatchState {
    engine: Arc<Engine>,
    first: Option<RunDiff>,
    receiver: Receiver<Uuid>,
    last_sha: String,
    done: bool,
}
