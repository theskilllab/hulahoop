//! Build room for a run that started light: what the heartbeats say of its
//! request, and the grant a claim's answer brings.

use super::{run_is_over, Executor, LiveRun, RunWatch};
use crate::client::{Beat, Room};
use crate::resources::Need;
use serde_json::Value;
use std::sync::atomic::Ordering;

impl RunWatch {
    /// What both heartbeat loops do with a reply: stop a run the server ended,
    /// remember waiting, apply a grant the claim's answer did not bring.
    pub(super) fn heard(&self, run_id: &str, beat: &Beat) {
        if let Some(status) = beat.status.as_deref().filter(|status| run_is_over(status)) {
            tracing::info!(run_id, %status, "the server stopped the run");
            self.stop();
        }
        let waiting = match beat.room {
            Some(Room::Waiting) => true,
            Some(Room::Granted(bytes)) => {
                if self.meter.grant_memory(bytes) {
                    tracing::info!(run_id, memory = ?bytes, "build room granted by the heartbeat");
                }
                false
            }
            None => false,
        };
        self.waiting.store(waiting, Ordering::SeqCst);
    }

    /// Whether the run waits for build room: the last heartbeat said so and
    /// no grant has come since, by the claim's answer either.
    pub(super) fn waits_for_room(&self) -> bool {
        self.waiting.load(Ordering::SeqCst) && self.meter.is_light()
    }
}

impl Executor {
    /// Applies a claim's `room` answer to the live run it names. A run that
    /// is gone is passed over.
    pub(super) fn grant(&self, live: &[LiveRun], room: &Value) {
        let run_id = room["runId"].as_str().unwrap_or_default();
        let Some(run) = live.iter().find(|run| run.run_id == run_id) else {
            tracing::info!(run_id, "build room granted to a run that is gone");
            return;
        };
        let need = Need::from_envelope(&room["need"]);
        if run.watch.meter.grant(need) {
            tracing::info!(run_id, memory = need.memory_bytes, "build room granted");
        }
    }
}
