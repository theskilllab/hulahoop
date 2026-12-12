//! The person tools for routines and the workspace's time zone. The rules
//! and their refusals are the engine's (`routines.rs`), shared with the
//! app's GraphQL.

mod runs;
mod told;

use super::person_tools::{workspace, Actor};
use super::tools::{optional, required, Args, Kind, Param, Tool, Type, When, WORKSPACE};
use super::Touched;
use crate::engine::Engine;
use crate::routines::routine::{NewRoutine, Routine, RoutineEdit};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use told::{deletes, next_run, restores, routine_json, toggles, zone, zone_back};

const ROUTINE: Param = required("routine", Type::Text, "A routine's id, or its exact name.");
const NAME: &str = "A short name, at most 80 characters.";
const PROMPT: &str = "What Lumi should do each time, at most 4000 bytes.";
const EVERY: &str = "daily or weekly.";
const AT: &str = "The time of day, HH:MM, 24-hour, in the workspace's time zone.";
const WEEKDAY: Param = optional(
    "weekday",
    Type::Text,
    "monday to sunday; needed when weekly.",
);

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "list_routines",
        kind: Kind::Person,
        when: When::Always,
        about: "List the workspace's routines, oldest first, with its time zone.",
        params: &[WORKSPACE],
    },
    Tool {
        name: "read_routine",
        kind: Kind::Person,
        when: When::Always,
        about: "Read one routine: its prompt, schedule, next run and run history.",
        params: &[ROUTINE, WORKSPACE],
    },
    Tool {
        name: "create_routine",
        kind: Kind::Person,
        when: When::Always,
        about: "Make a routine: a prompt Lumi is given daily or weekly, acting for you. Lumi does this only when asked in the conversation.",
        params: &[
            required("name", Type::Text, NAME),
            required("prompt", Type::Text, PROMPT),
            required("every", Type::Text, EVERY),
            required("at", Type::Text, AT),
            WEEKDAY,
            WORKSPACE,
        ],
    },
    Tool {
        name: "update_routine",
        kind: Kind::Person,
        when: When::Always,
        about: "Change a routine; what is left out stays. Lumi does this only when asked in the conversation.",
        params: &[
            ROUTINE,
            optional("name", Type::Text, NAME),
            optional("prompt", Type::Text, PROMPT),
            optional("every", Type::Text, EVERY),
            optional("at", Type::Text, AT),
            WEEKDAY,
            WORKSPACE,
        ],
    },
    Tool {
        name: "stop_routine",
        kind: Kind::Person,
        when: When::Always,
        about: "Stop a routine running until it is started again. Lumi does this only when asked in the conversation.",
        params: &[ROUTINE, WORKSPACE],
    },
    Tool {
        name: "start_routine",
        kind: Kind::Person,
        when: When::Always,
        about: "Start a stopped routine again. Lumi does this only when asked in the conversation.",
        params: &[ROUTINE, WORKSPACE],
    },
    Tool {
        name: "run_routine",
        kind: Kind::Person,
        when: When::Always,
        about: "Run a routine now, whether it is active or stopped. Lumi does this only when asked in the conversation.",
        params: &[ROUTINE, WORKSPACE],
    },
    Tool {
        name: "delete_routine",
        kind: Kind::Person,
        when: When::Always,
        about: "Delete a routine; it never runs again. Lumi does this only when asked in the conversation.",
        params: &[ROUTINE, WORKSPACE],
    },
    Tool {
        name: "set_time_zone",
        kind: Kind::Person,
        when: When::Always,
        about: "Set the time zone the workspace's routines keep time in; owner only. Lumi does this only when asked in the conversation.",
        params: &[
            required("time_zone", Type::Text, "An IANA name such as Asia/Jakarta."),
            WORKSPACE,
        ],
    },
];

/// Whether `tool` is one of the person tools here.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS
        .iter()
        .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

pub(super) async fn call(
    engine: &Engine,
    actor: &Actor,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "list_routines" => list(engine, actor, args, touched).await,
        "create_routine" => create(engine, actor, args, touched).await,
        "set_time_zone" => set_time_zone(engine, actor, args, touched).await,
        other => {
            let before = routine(engine, actor, args, touched).await?;
            on_routine(engine, actor, other, args, touched, before).await
        }
    }
}

/// The tools that act on one named routine.
async fn on_routine(
    engine: &Engine,
    actor: &Actor,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
    before: Routine,
) -> Result<Value> {
    let (id, user) = (before.id, actor.user);
    let after = match tool {
        "read_routine" => return runs::read(engine, &before).await,
        "run_routine" => return runs::run_now(engine, actor, &before).await,
        "update_routine" => {
            let edit = RoutineEdit {
                name: text(args, "name"),
                prompt: text(args, "prompt"),
                every: text(args, "every"),
                at: text(args, "at"),
                weekday: text(args, "weekday"),
            };
            let after = engine.update_routine(id, user, edit).await?;
            touched.undo = Some(restores(&before)?);
            after
        }
        "stop_routine" => {
            touched.undo = toggles(&before, "start_routine", true);
            engine.stop_routine(id, user).await?
        }
        "start_routine" => {
            touched.undo = toggles(&before, "stop_routine", false);
            engine.start_routine(id, user).await?
        }
        "delete_routine" => {
            let deleted = engine.delete_routine(id, user).await?;
            return Ok(json!({ "deleted": deleted.name }));
        }
        other => bail!("no routine tool {other}"),
    };
    let zone = zone(engine, after.workspace_id).await?;
    routine_json(engine, &after, &zone).await
}

/// The `routine` argument, in the `workspace` argument's workspace. The call
/// is recorded against the routine's own workspace, which an id may name
/// apart from the one given.
async fn routine(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Routine> {
    let workspace = workspace(engine, actor.user, args, touched).await?;
    let found = engine
        .routine_for(actor.user, workspace, args.given("routine"))
        .await?;
    touched.workspace = Some(found.workspace_id);
    Ok(found)
}

async fn list(engine: &Engine, actor: &Actor, args: &Args, touched: &mut Touched) -> Result<Value> {
    let workspace = workspace(engine, actor.user, args, touched).await?;
    let zone = zone(engine, workspace).await?;
    let mut routines = Vec::new();
    for routine in engine.routines(workspace, actor.user).await? {
        let mut row = routine_json(engine, &routine, &zone).await?;
        row["last_run"] = runs::last(engine, routine.id, zone.tz).await?;
        routines.push(row);
    }
    Ok(json!({
        "time_zone": zone.tz.name(),
        "time_zone_set": zone.set,
        "routines": routines,
    }))
}

async fn create(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let workspace = workspace(engine, actor.user, args, touched).await?;
    let new = NewRoutine {
        name: args.given("name").into(),
        prompt: args.given("prompt").into(),
        every: args.given("every").into(),
        at: args.given("at").into(),
        weekday: text(args, "weekday"),
    };
    let job = actor.lumi.as_ref().map(|ask| ask.job);
    let made = engine
        .create_routine(workspace, actor.user, new, job)
        .await?;
    touched.undo = Some(deletes(&made));
    let zone = zone(engine, workspace).await?;
    routine_json(engine, &made, &zone).await
}

async fn set_time_zone(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let workspace = workspace(engine, actor.user, args, touched).await?;
    let former = zone(engine, workspace).await?;
    let former = former.set.then(|| former.tz.name());
    let updated = engine
        .set_time_zone(workspace, actor.user, args.given("time_zone"))
        .await?;
    let now = updated.time_zone.as_deref();
    touched.undo = zone_back(workspace, former, now);
    let zone = zone(engine, workspace).await?;
    let routines: Vec<Value> = engine
        .routines(workspace, actor.user)
        .await?
        .iter()
        .filter(|routine| routine.active)
        .map(|routine| json!({ "name": routine.name, "next_run": next_run(routine, zone.tz) }))
        .collect();
    Ok(json!({ "time_zone": zone.tz.name(), "routines": routines }))
}

fn text(args: &Args, name: &str) -> Option<String> {
    args.text(name).map(str::to_string)
}
