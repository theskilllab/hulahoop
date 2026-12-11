//! The person tool for the Ready marker: mark a task in Backlog Ready or
//! Unplanned. The rule and its refusal are the engine's (`engine/ready.rs`),
//! shared with the app's toggle.

use super::person_tools::task;
use super::tools::{required, Args, Kind, Tool, Type, When, TASK};
use super::Touched;
use crate::engine::Engine;
use crate::model::Issue;
use anyhow::{bail, Result};
use hulahoop_core::IssueStatus;
use serde_json::{json, Value};
use uuid::Uuid;

/// What `as` takes, the first meaning Ready.
const STATES: [&str; 2] = ["ready", "unplanned"];

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "mark_task",
    kind: Kind::Person,
    when: When::Always,
    about: "Mark a task in Backlog as Ready or Unplanned. Ready is a person's judgement that the description is good enough to work from; nothing is enforced by it.",
    params: &[
        TASK,
        required("as", Type::OneOf(&STATES), "ready or unplanned."),
    ],
}];

/// Whether `tool` is one of the person tools here.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS
        .iter()
        .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    match tool {
        "mark_task" => {
            let ready = args.given("as") == STATES[0];
            let marked = engine.set_ready(issue.id, ready).await?;
            Ok(json!({ "key": marked.issue_key, "ready": marked.ready }))
        }
        other => bail!("no marker tool {other}"),
    }
}

/// An optional flag as given, or `None` when it was left out. `Args::flag`
/// only answers with a default, so a flag that reads the same under both
/// defaults was given.
pub(super) fn given_flag(args: &Args, name: &str) -> Option<bool> {
    let given = args.flag(name, false);
    (given == args.flag(name, true)).then_some(given)
}

/// Adds the Ready marker to a task's JSON when it is in Backlog: elsewhere
/// the marker is kept but means nothing, so it is not shown.
pub(super) fn add_ready(task: &mut Value, issue: &Issue) {
    if issue.status_enum() != IssueStatus::Backlog {
        return;
    }
    if let Some(fields) = task.as_object_mut() {
        fields.insert("ready".into(), Value::Bool(issue.ready));
    }
}
