//! The run tool a turn started light calls before anything heavy. It asks
//! for build room once and holds the call until the claim grants it, or
//! answers `waiting` after a while so the agent calls again; the request
//! lives on the run row, so it keeps its place between calls.

use super::tools::{Kind, Tool, When};
use crate::engine::Engine;
use crate::model::Run;
use crate::services::RunService;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::{self, Instant};
use uuid::Uuid;

/// How long one call holds before it answers `waiting`: well inside what a
/// harness waits on a tool call.
const ROOM_HOLD_SECS: u64 = 240;
/// How often a holding call reads its run again when nothing woke it: a run
/// that ended in a way no hook announces is seen within this.
const RECHECK: Duration = Duration::from_secs(2);
const NEXT: &str =
    "Call ask_for_build_room again now, and do nothing else until it answers granted.";

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "ask_for_build_room",
    kind: Kind::Run,
    when: When::Always,
    about: "Ask for memory to build or test. Call it before a build, a test run or anything else heavy, and wait for it; call it again while it answers waiting.",
    params: &[],
}];

/// Ask for build room for `run` and wait for it. A run that did not start
/// light, or was granted already, has its room at once.
pub(crate) async fn ask(engine: &Engine, run: &Run) -> Result<Value> {
    if run.allowance_bytes.is_none() || run.room_granted_at.is_some() {
        return Ok(granted(run.room_memory_bytes));
    }
    RunService::new(&engine.db).ask_room(run.id).await?;
    wait_for_room(engine, run.id, Duration::from_secs(ROOM_HOLD_SECS)).await
}

/// Wait at most `hold` for the run's room to be granted: `granted` with the
/// memory when it is, `waiting` with the reason when the hold runs out. An
/// error once the run is no longer running.
pub(crate) async fn wait_for_room(engine: &Engine, run_id: Uuid, hold: Duration) -> Result<Value> {
    let deadline = Instant::now() + hold;
    loop {
        // Made before the read, so a grant between the two still wakes it.
        let woken = engine.room_granted.notified();
        let run = RunService::new(&engine.db).get(run_id).await?;
        if run.room_granted_at.is_some() {
            return Ok(granted(run.room_memory_bytes));
        }
        if run.status != "running" {
            bail!("the run is no longer running");
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(waiting(&run));
        }
        // Woken or not, the run is read again.
        let _ = time::timeout(left.min(RECHECK), woken).await;
    }
}

fn granted(memory_bytes: Option<i64>) -> Value {
    let mut answer = json!({ "room": "granted" });
    if let Some(bytes) = memory_bytes {
        answer["memory_bytes"] = json!(bytes);
    }
    answer
}

fn waiting(run: &Run) -> Value {
    json!({
        "room": "waiting",
        "reason": run.wait_reason.as_deref().unwrap_or("Waiting for room"),
        "next": NEXT,
    })
}
