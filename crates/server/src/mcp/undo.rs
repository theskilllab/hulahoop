//! Undo for a person tool's change: the inverse person tool call, built by the
//! handler from the task as it was before, and run later as the person who
//! presses Undo. The inverse names everything by id, so it cannot land on a
//! task of another workspace that shares a key.

use super::change_tools::NONE;
use super::person_tools::{self, Actor};
use super::tools::{self, Kind};
use super::{record, Caller, Touched};
use crate::engine::Engine;
use crate::model::Issue;
use crate::tasks::LOCAL_HUMAN;
use anyhow::{anyhow, Result};
use hulahoop_core::IssueStatus;
use serde_json::{json, Map, Value};
use uuid::Uuid;

/// A person tool call that puts a change back.
#[derive(Debug, Clone)]
pub(crate) struct UndoCall {
    pub tool: &'static str,
    pub arguments: Value,
}

impl UndoCall {
    /// The call as stored on the change's record: `{"tool", "arguments"}`.
    pub fn to_json(&self) -> String {
        json!({ "tool": self.tool, "arguments": self.arguments }).to_string()
    }
}

/// `set_priority` back to the priority the task had.
pub(super) fn priority(before: &Issue) -> UndoCall {
    UndoCall {
        tool: "set_priority",
        arguments: json!({ "task": before.id.to_string(), "priority": before.priority }),
    }
}

/// `update_task` with the title and body the task had, only those the change
/// gave.
pub(super) fn text(before: &Issue, title_given: bool, body_given: bool) -> UndoCall {
    let mut arguments = Map::new();
    arguments.insert("task".into(), json!(before.id.to_string()));
    if title_given {
        arguments.insert("title".into(), json!(before.title));
    }
    if body_given {
        arguments.insert("body".into(), json!(before.body));
    }
    UndoCall {
        tool: "update_task",
        arguments: Value::Object(arguments),
    }
}

/// `set_milestone` back to the milestone the task had, or none.
pub(super) fn milestone(before: &Issue) -> UndoCall {
    let milestone = before
        .milestone_id
        .map_or_else(|| NONE.to_string(), |id| id.to_string());
    UndoCall {
        tool: "set_milestone",
        arguments: json!({ "task": before.id.to_string(), "milestone": milestone }),
    }
}

/// `set_assignee` back to the agent the task had, the local person, or
/// nobody.
pub(super) fn assignee(before: &Issue) -> UndoCall {
    let assignee = match (before.assignee_type.as_deref(), &before.assignee_id) {
        (Some("human"), _) => LOCAL_HUMAN,
        (Some("agent"), Some(agent)) => agent.as_str(),
        _ => NONE,
    };
    UndoCall {
        tool: "set_assignee",
        arguments: json!({ "task": before.id.to_string(), "assignee": assignee }),
    }
}

/// `move_task` back to the status the task had. None when the move started a
/// run (a move back would not stop it), when it went to or from done (a
/// finish and a merge are not put back by a move), or when the workflow does
/// not declare the move back.
pub(super) async fn moved(
    engine: &Engine,
    before: &Issue,
    target: IssueStatus,
    started: bool,
) -> Result<Option<UndoCall>> {
    let had = before.status_enum();
    if started || had == IssueStatus::Done || target == IssueStatus::Done {
        return Ok(None);
    }
    let back = engine.workflow_moves(before.workspace_id, target).await?;
    if !back.contains(&had) {
        return Ok(None);
    }
    Ok(Some(UndoCall {
        tool: "move_task",
        arguments: json!({ "task": before.id.to_string(), "status": before.status }),
    }))
}

/// The other of `add_after` and `remove_after`, with the same two tasks.
/// None for an `add_after` of a link that was already there (Undo would
/// remove a link this call did not add), and for a `remove_after` that
/// started a run (putting the link back would not stop it).
pub(super) fn after(
    tool: &str,
    task: Uuid,
    after: Uuid,
    was_linked: bool,
    started: bool,
) -> Option<UndoCall> {
    let inverse = match tool {
        "add_after" if !was_linked => "remove_after",
        "remove_after" if !started => "add_after",
        _ => return None,
    };
    Some(UndoCall {
        tool: inverse,
        arguments: json!({ "task": task.to_string(), "after": after.to_string() }),
    })
}

/// `archive_note` with the archived state the note had; none when the call
/// did not change it.
pub(super) fn note(id: Uuid, archived: bool, was_archived: bool) -> Option<UndoCall> {
    (archived != was_archived).then(|| UndoCall {
        tool: "archive_note",
        arguments: json!({ "id": id.to_string(), "archived": was_archived }),
    })
}

/// `forget_note` of a note a save wrote. A note it replaced comes back with it.
pub(super) fn remembered(id: Uuid) -> UndoCall {
    UndoCall {
        tool: "forget_note",
        arguments: json!({ "id": id.to_string() }),
    }
}

/// Runs the person tool `tool` as `user`, the way an MCP person call does:
/// validated, held to the person's access and recorded as a `person` call.
/// Returns the tool's result, or its refusal as the error.
pub async fn call_as_person(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    arguments: &Value,
) -> Result<Value> {
    let found = tools::find(Kind::Person, tool, false)
        .ok_or_else(|| anyhow!("there is no tool named {tool:?}"))?;
    let args = tools::validate(found, Some(arguments)).map_err(|why| anyhow!(why))?;
    let actor = Actor { user, lumi: None };
    let mut touched = Touched::default();
    // Boxed: an undo runs inside the GraphQL mutation's future, and the tool
    // table's future held inline there outgrew a 2 MiB thread stack.
    let outcome = Box::pin(person_tools::call(
        engine,
        &actor,
        tool,
        &args,
        &mut touched,
    ))
    .await;
    let error = outcome.as_ref().err().map(|error| format!("{error:#}"));
    let caller = Caller::Person { user };
    if let Err(failure) = record(engine, &caller, &touched, tool, &args, error.as_deref()).await {
        tracing::warn!("recording an MCP call: {failure:#}");
    }
    outcome
}
