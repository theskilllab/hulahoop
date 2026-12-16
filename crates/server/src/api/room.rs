//! What the runner API says of build room: a claim that grants it, and where
//! a run's request stands on every heartbeat.

use super::RunEnvelope;
use crate::capacity::Need;
use crate::engine::{Engine, RoomState};
use anyhow::Result;
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// The answer to a claim: a run to start, as before, or build room for a run
/// the runner already has.
#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum ClaimAnswer {
    Run(Box<RunEnvelope>),
    Room { room: RoomGrant },
}

/// Build room granted to a running run: it may now take `need`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RoomGrant {
    pub(super) run_id: Uuid,
    pub(super) need: Need,
}

/// The `room` of a heartbeat's reply: none for a run that did not start
/// light or has not asked, else whether it waits or was granted, and how
/// much memory.
pub(crate) async fn heartbeat_room(engine: &Engine, id: Uuid) -> Result<Option<Value>> {
    Ok(engine.room_state(id).await?.map(|state| match state {
        RoomState::Waiting => json!({ "state": "waiting" }),
        RoomState::Granted { memory_bytes } => {
            json!({ "state": "granted", "need": { "memoryBytes": memory_bytes } })
        }
    }))
}
