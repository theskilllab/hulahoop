//! Where a run started light stands with the build room it asked for, as the
//! runner's heartbeat reads it.

use crate::engine::Engine;
use crate::services::RunService;
use anyhow::Result;
use uuid::Uuid;

/// Where a request for build room stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomState {
    /// Asked and not granted yet.
    Waiting,
    /// Granted: the run may take `memory_bytes`, when the grant said.
    Granted { memory_bytes: Option<i64> },
}

impl Engine {
    /// Where the run's request for build room stands; none for a run that
    /// did not start light or has not asked.
    pub async fn room_state(&self, run_id: Uuid) -> Result<Option<RoomState>> {
        let Some(run) = RunService::new(&self.db).find(run_id).await? else {
            return Ok(None);
        };
        if run.allowance_bytes.is_none() || run.room_asked_at.is_none() {
            return Ok(None);
        }
        Ok(Some(match run.room_granted_at {
            Some(_) => RoomState::Granted {
                memory_bytes: run.room_memory_bytes,
            },
            None => RoomState::Waiting,
        }))
    }
}
