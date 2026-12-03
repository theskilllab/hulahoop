//! The tools for a task's checklists: read the items of its plan or its
//! description, and, for a run, tick one.

use super::tools::{optional, required, Args, Kind, Tool, Type, When};
use crate::checklists::LISTS;
use crate::engine::Engine;
use crate::model::{Issue, Run};
use anyhow::{bail, Result};
use serde_json::{json, Value};

const LIST_ABOUT: &str =
    "plan: the task's plan. task: the checklist in the task's description, such as its \"Done when\" list.";

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "read_checklist",
        kind: Kind::Run,
        when: When::Always,
        about: "The checklist items of this task's plan or description, numbered, with which are done.",
        params: &[
            required("list", Type::OneOf(&LISTS), LIST_ABOUT),
            optional("task", Type::Text, "The run's own task, by id or key; any other task is refused."),
        ],
    },
    Tool {
        name: "check_item",
        kind: Kind::Run,
        when: When::Always,
        about: "Tick a checklist item you have finished or verified. Takes effect when the turn ends with a verdict.",
        params: &[
            required("list", Type::OneOf(&LISTS), LIST_ABOUT),
            required("item", Type::Number, "The item's number, from read_checklist."),
            optional("done", Type::Flag, "false unticks an item that turned out not to be done; true when left out."),
        ],
    },
    Tool {
        name: "read_checklist",
        kind: Kind::Person,
        when: When::Always,
        about: "The checklist items of a task's plan or description, numbered, with which are done.",
        params: &[
            required("task", Type::Text, "A task id, or a key such as HUL-4."),
            required("list", Type::OneOf(&LISTS), LIST_ABOUT),
        ],
    },
];

/// `read_checklist`, for a run on its own task and for a person on any task
/// of theirs.
pub(super) async fn read(engine: &Engine, issue: &Issue, args: &Args) -> Result<Value> {
    let list = args.given("list");
    let items = engine.checklist(issue, list).await?;
    let done = items.iter().filter(|item| item.done).count();
    Ok(json!({ "list": list, "done": done, "total": items.len(), "items": items }))
}

/// `check_item`.
pub(super) async fn check(engine: &Engine, run: &Run, issue: &Issue, args: &Args) -> Result<Value> {
    let Some(number) = args.number("item") else {
        bail!("check_item needs item");
    };
    let item = engine
        .record_check(
            run,
            issue,
            args.given("list"),
            number,
            args.flag("done", true),
        )
        .await?;
    Ok(json!({
        "recorded": "check",
        "item": item.number,
        "text": item.text,
        "done": item.done,
        "takes_effect": "when the turn ends with a verdict",
    }))
}
