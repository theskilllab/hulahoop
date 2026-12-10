//! The tools for sub-tasks and `after` links. They are a person's: a run reads
//! the links in `read_task` and changes none of them. The rules and refusals
//! are the engine's (`sub_tasks.rs`).

use super::person_tools::task_named;
use super::tools::{required, Args, Kind, Param, Tool, Type, When};
use super::{undo, Touched};
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueLinkService, RunService};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use uuid::Uuid;

const TASK: Param = required("task", Type::Text, "A task id, or a key such as HUL-4.");
const PARENT: Param = required(
    "task",
    Type::Text,
    "The parent task, by id or key such as HUL-4.",
);
const AFTER: Param = required(
    "after",
    Type::Text,
    "The task it comes after, by id or key.",
);
/// One entry of `reorder_sub_tasks`' order.
const ORDERED: &[Param] = &[TASK];

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "create_sub_task",
        kind: Kind::Person,
        when: When::Always,
        about: "File a sub-task of a task from a title. It takes the parent's project, priority and milestone and goes last in the parent's order.",
        params: &[PARENT, required("title", Type::Text, "The sub-task's title.")],
    },
    Tool {
        name: "link_sub_task",
        kind: Kind::Person,
        when: When::Always,
        about: "Make an existing task the last sub-task of another. A task under another parent moves; the answer says from where.",
        params: &[PARENT, required("sub_task", Type::Text, "The task to make a sub-task, by id or key.")],
    },
    Tool {
        name: "detach_sub_task",
        kind: Kind::Person,
        when: When::Always,
        about: "Take a sub-task out of its parent. The task itself is kept.",
        params: &[TASK],
    },
    Tool {
        name: "reorder_sub_tasks",
        kind: Kind::Person,
        when: When::Always,
        about: "Put a parent's sub-tasks in a new order. The list names every sub-task of the parent exactly once.",
        params: &[PARENT, required("sub_tasks", Type::Objects(ORDERED), "The sub-tasks in their new order, first first.")],
    },
    Tool {
        name: "add_after",
        kind: Kind::Person,
        when: When::Always,
        about: "Say that a task comes after another: it starts once the other has merged. A circle of these links is refused.",
        params: &[TASK, AFTER],
    },
    Tool {
        name: "remove_after",
        kind: Kind::Person,
        when: When::Always,
        about: "Remove the link that a task comes after another.",
        params: &[TASK, AFTER],
    },
];

/// Whether `tool` is one of these.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS.iter().any(|offered| offered.name == tool)
}

pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "create_sub_task" => {
            let parent = task_named(engine, user, args.given("task"), touched).await?;
            let made = engine
                .create_sub_task(parent.id, args.given("title"))
                .await?;
            Ok(
                json!({ "id": made.id, "key": made.issue_key, "status": made.status,
                       "part_of": parent.issue_key }),
            )
        }
        "link_sub_task" => link(engine, user, args, touched).await,
        "detach_sub_task" => {
            let issue = task_named(engine, user, args.given("task"), touched).await?;
            let detached = engine.detach_sub_task(issue.id).await?;
            Ok(json!({ "key": issue.issue_key, "was_part_of": detached.was_part_of.issue_key }))
        }
        "reorder_sub_tasks" => reorder(engine, user, args, touched).await,
        "add_after" | "remove_after" => after(engine, user, tool, args, touched).await,
        other => bail!("no link tool {other}"),
    }
}

async fn link(engine: &Engine, user: Uuid, args: &Args, touched: &mut Touched) -> Result<Value> {
    let child = task_named(engine, user, args.given("sub_task"), touched).await?;
    let parent = task_named(engine, user, args.given("task"), touched).await?;
    let linked = engine.link_sub_task(child.id, parent.id).await?;
    Ok(json!({ "key": child.issue_key, "part_of": parent.issue_key,
               "moved_from": linked.moved_from.map(|old| old.issue_key) }))
}

async fn reorder(engine: &Engine, user: Uuid, args: &Args, touched: &mut Touched) -> Result<Value> {
    let mut order = Vec::new();
    for item in args.items("sub_tasks") {
        order.push(
            task_named(engine, user, item.given("task"), touched)
                .await?
                .id,
        );
    }
    let parent = task_named(engine, user, args.given("task"), touched).await?;
    engine.reorder_sub_tasks(parent.id, &order).await?;
    let sub_tasks = IssueLinkService::new(&engine.db)
        .sub_tasks_of(&[parent.id])
        .await?;
    let keys: Vec<String> = sub_tasks
        .into_iter()
        .map(|(_, issue)| issue.issue_key)
        .collect();
    Ok(json!({ "key": parent.issue_key, "sub_tasks": keys }))
}

async fn after(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let before = task_named(engine, user, args.given("after"), touched).await?;
    let issue = task_named(engine, user, args.given("task"), touched).await?;
    let links = IssueLinkService::new(&engine.db);
    let runs = RunService::new(&engine.db);
    let was_linked = links
        .direct(issue.id, true)
        .await?
        .iter()
        .any(|linked| linked.id == before.id);
    let idle = runs.live_on(issue.id).await?.is_none();
    if tool == "add_after" {
        engine.add_after(issue.id, before.id).await?;
    } else {
        engine.remove_after(issue.id, before.id).await?;
    }
    let started = idle && runs.live_on(issue.id).await?.is_some();
    touched.undo = undo::after(tool, issue.id, before.id, was_linked, started);
    let comes_after = links.direct(issue.id, true).await?;
    Ok(json!({ "key": issue.issue_key, "comes_after": issue_keys(comes_after) }))
}

fn issue_keys(issues: Vec<Issue>) -> Vec<String> {
    issues.into_iter().map(|issue| issue.issue_key).collect()
}

/// `read_task`'s link fields: `part_of`, `sub_tasks` in order, `comes_after`
/// and `followed_by`.
pub(super) async fn link_fields(engine: &Engine, issue: &Issue) -> Result<Map<String, Value>> {
    let links = IssueLinkService::new(&engine.db);
    let part_of = links
        .parents_of(&[issue.id])
        .await?
        .into_iter()
        .next()
        .map(|(_, parent)| parent.issue_key);
    let sub_tasks: Vec<Value> = links
        .sub_tasks_of(&[issue.id])
        .await?
        .into_iter()
        .map(|(_, t)| json!({ "id": t.id, "key": t.issue_key, "title": t.title, "status": t.status }))
        .collect();
    let mut fields = Map::new();
    fields.insert("part_of".into(), json!(part_of));
    fields.insert("sub_tasks".into(), json!(sub_tasks));
    fields.insert(
        "comes_after".into(),
        json!(issue_keys(links.direct(issue.id, true).await?)),
    );
    fields.insert(
        "followed_by".into(),
        json!(issue_keys(links.direct(issue.id, false).await?)),
    );
    Ok(fields)
}
