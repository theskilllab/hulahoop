//! Running a routine now and telling its run history. The rules and their
//! refusals are the engine's, shared with the app's `runRoutineNow`.

use super::told::{firing_json, routine_json, zone};
use crate::engine::Engine;
use crate::mcp::person_tools::Actor;
use crate::routines::routine::Routine;
use crate::services::RoutineFiringService;
use anyhow::Result;
use chrono_tz::Tz;
use serde_json::{json, Value};
use uuid::Uuid;

/// How many firings `read_routine` tells, newest first.
const RUNS_TOLD: i64 = 20;

/// `run_routine`: fires `routine` now for `actor`. A firing that could not
/// start is answered as `failed` with its reason, not as an error.
pub(super) async fn run_now(engine: &Engine, actor: &Actor, routine: &Routine) -> Result<Value> {
    let firing = engine.run_routine_now(routine.id, actor.user).await?;
    Ok(json!({
        "routine": routine.name,
        "firing": firing.id,
        "status": firing.status,
        "reason": firing.reason,
    }))
}

/// `read_routine`: the routine with its newest firings.
pub(super) async fn read(engine: &Engine, routine: &Routine) -> Result<Value> {
    let zone = zone(engine, routine.workspace_id).await?;
    let mut told = routine_json(engine, routine, &zone).await?;
    let firings = RoutineFiringService::new(&engine.db)
        .of_routine(routine.id, RUNS_TOLD)
        .await?;
    let runs: Vec<Value> = firings
        .iter()
        .map(|firing| firing_json(firing, zone.tz))
        .collect();
    told["runs"] = json!(runs);
    Ok(told)
}

/// The newest firing of `routine`, or null when it never fired.
pub(super) async fn last(engine: &Engine, routine: Uuid, tz: Tz) -> Result<Value> {
    let newest = RoutineFiringService::new(&engine.db)
        .of_routine(routine, 1)
        .await?;
    Ok(newest
        .first()
        .map_or(Value::Null, |firing| firing_json(firing, tz)))
}
