//! What the routine tools answer, and the calls that put their changes back.
//! Every inverse names the routine by id and carries its workspace, so Undo
//! cannot land on a routine of the same name elsewhere.

use crate::engine::Engine;
use crate::mcp::undo::UndoCall;
use crate::routines::routine::{Routine, RoutineFiring};
use crate::routines::schedule::zone_named;
use crate::services::{UserService, WorkspaceService};
use anyhow::Result;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value};
use uuid::Uuid;

/// A workspace's time zone, and whether an owner ever set it.
pub(super) struct Zone {
    pub tz: Tz,
    pub set: bool,
}

/// The zone of `workspace`, from one read of its row.
pub(super) async fn zone(engine: &Engine, workspace: Uuid) -> Result<Zone> {
    let workspace = WorkspaceService::new(&engine.db).get(workspace).await?;
    Ok(Zone {
        tz: zone_named(workspace.time_zone.as_deref()),
        set: workspace.time_zone.is_some(),
    })
}

/// A routine as the tools answer it, its next run in the workspace's zone.
pub(super) async fn routine_json(engine: &Engine, routine: &Routine, zone: &Zone) -> Result<Value> {
    let schedule = routine.schedule()?;
    let creator = match routine.created_by {
        Some(user) => UserService::new(&engine.db).find(user).await?,
        None => None,
    };
    Ok(json!({
        "id": routine.id,
        "name": routine.name,
        "prompt": routine.prompt,
        "every": routine.every,
        "at": routine.at,
        "weekday": schedule.weekday_name(),
        "schedule": schedule.told(),
        "time_zone": zone.tz.name(),
        "active": routine.active,
        "next_run": next_run(routine, zone.tz),
        "for": creator.map(|user| user.name),
    }))
}

/// The next run in RFC 3339 with `tz`'s offset, since Lumi tells it to a
/// person who lives in that zone.
pub(super) fn next_run(routine: &Routine, tz: Tz) -> Option<String> {
    routine.next_fire_at.map(|at| local(at, tz))
}

/// One firing of the run history as the tools answer it, its times in the
/// workspace's zone like `next_run`; `finished_at` is null while it runs.
pub(super) fn firing_json(firing: &RoutineFiring, tz: Tz) -> Value {
    json!({
        "id": firing.id,
        "trigger": firing.trigger,
        "status": firing.status,
        "reason": firing.reason,
        "due_at": local(firing.due_at, tz),
        "started_at": local(firing.started_at, tz),
        "finished_at": firing.finished_at.map(|at| local(at, tz)),
    })
}

fn local(at: DateTime<Utc>, tz: Tz) -> String {
    at.with_timezone(&tz).to_rfc3339()
}

/// `delete_routine` for a routine just made.
pub(super) fn deletes(routine: &Routine) -> UndoCall {
    UndoCall {
        tool: "delete_routine",
        arguments: named(routine),
    }
}

/// `update_routine` with everything the routine had before, whatever the
/// change touched, so a weekly routine made daily gets its weekday back.
pub(super) fn restores(before: &Routine) -> Result<UndoCall> {
    let mut arguments = named(before);
    let fields = [
        ("name", &before.name),
        ("prompt", &before.prompt),
        ("every", &before.every),
        ("at", &before.at),
    ];
    for (field, value) in fields {
        arguments[field] = json!(value);
    }
    if let Some(weekday) = before.schedule()?.weekday_name() {
        arguments["weekday"] = json!(weekday);
    }
    Ok(UndoCall {
        tool: "update_routine",
        arguments,
    })
}

/// `tool`, the opposite of the call, only when the routine was `was_active`
/// before it: stopping a stopped routine changed nothing to put back.
pub(super) fn toggles(before: &Routine, tool: &'static str, was_active: bool) -> Option<UndoCall> {
    (before.active == was_active).then(|| UndoCall {
        tool,
        arguments: named(before),
    })
}

/// `set_time_zone` back to the former zone, `UTC` when none was set; none
/// when the zone did not change.
pub(super) fn zone_back(
    workspace: Uuid,
    former: Option<&str>,
    now: Option<&str>,
) -> Option<UndoCall> {
    (former != now).then(|| UndoCall {
        tool: "set_time_zone",
        arguments: json!({
            "time_zone": former.unwrap_or("UTC"),
            "workspace": workspace.to_string(),
        }),
    })
}

fn named(routine: &Routine) -> Value {
    json!({
        "routine": routine.id.to_string(),
        "workspace": routine.workspace_id.to_string(),
    })
}
