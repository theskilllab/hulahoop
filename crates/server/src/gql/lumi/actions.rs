//! What Lumi did, for GraphQL: a reply's actions and a task's, read from the
//! record of Lumi's calls, and what a reply carries beside its words.

use super::LumiSource;
use crate::db::Db;
use crate::lumi::actions::told;
use crate::model::LumiMessage;
use crate::services::mcp_calls::LumiCall;
use crate::services::{IssueService, McpCallService};
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_core::LumiSkipped as SkippedEntry;
use uuid::Uuid;

/// How many actions one list shows.
const MOST_ACTIONS: usize = 200;

/// A change Lumi made, or tried to make, for a person.
#[derive(SimpleObject)]
pub struct LumiAction {
    /// The `mcp_calls` row.
    pub id: Uuid,
    /// `done` or `refused`.
    pub state: String,
    /// The panel's row: "Moved HUL-3 to todo".
    pub text: String,
    /// The task's activity row: "moved this task to todo".
    pub activity: String,
    /// Why the change was refused, on a refused row.
    pub reason: Option<String>,
    /// The heading the row is listed under, if any.
    pub group: Option<String>,
    pub task: Option<LumiSource>,
    /// `never` or `none`.
    pub undo: String,
    /// The name of the person Lumi acted for.
    #[graphql(name = "for")]
    pub for_: String,
    /// Whether Lumi acted for the signed-in person.
    pub for_me: bool,
    pub created_at: DateTime<Utc>,
}

/// Something Lumi chose not to do, with the task it concerns when that names
/// one in the workspace.
#[derive(SimpleObject)]
pub struct LumiSkipped {
    pub task: Option<LumiSource>,
    pub reason: String,
}

/// The action a call is, or `None` for a call that only read.
pub(crate) fn action(call: LumiCall, me: Option<Uuid>) -> Option<LumiAction> {
    let told = told(
        &call.tool,
        &call.arguments,
        call.key.as_deref(),
        call.issue_id.is_some(),
    )?;
    let task = match (call.issue_id, call.key, call.title) {
        (Some(issue_id), Some(key), Some(title)) => Some(LumiSource {
            issue_id,
            key,
            title,
        }),
        _ => None,
    };
    let undo = if call.ok && told.never {
        "never"
    } else {
        "none"
    };
    Some(LumiAction {
        id: call.id,
        state: if call.ok { "done" } else { "refused" }.to_string(),
        text: told.text,
        activity: told.activity,
        reason: if call.ok { None } else { call.error },
        group: told.group.map(str::to_string),
        task,
        undo: undo.to_string(),
        for_: call.user_name.unwrap_or_else(|| "someone".to_string()),
        for_me: me.is_some() && call.user_id == me,
        created_at: call.created_at,
    })
}

fn actions(calls: Vec<LumiCall>, me: Option<Uuid>) -> Vec<LumiAction> {
    calls
        .into_iter()
        .filter_map(|call| action(call, me))
        .take(MOST_ACTIONS)
        .collect()
}

/// The actions of a reply's job, oldest first; none on a question.
pub(crate) async fn of_message(
    db: &Db,
    message: &LumiMessage,
    me: Option<Uuid>,
) -> Result<Vec<LumiAction>> {
    let Some(job) = message.job_id else {
        return Ok(Vec::new());
    };
    let calls = McpCallService::new(db).actions_of_job(job).await?;
    Ok(actions(calls, me))
}

/// The changes Lumi made on a task, oldest first.
pub(crate) async fn on_task(db: &Db, issue: Uuid, me: Option<Uuid>) -> Result<Vec<LumiAction>> {
    let calls = McpCallService::new(db).actions_on_task(issue).await?;
    Ok(actions(calls, me))
}

/// A reply's quick replies.
pub(crate) fn chips_of(message: &LumiMessage) -> Result<Vec<String>> {
    match &message.chips {
        Some(text) => Ok(serde_json::from_str(text)?),
        None => Ok(Vec::new()),
    }
}

/// A reply's skipped entries, each task resolved in the message's
/// workspace. A key that names no task there is kept in the reason, so
/// nothing Lumi said is lost.
pub(crate) async fn skipped_of(db: &Db, message: &LumiMessage) -> Result<Vec<LumiSkipped>> {
    let Some(text) = &message.skipped else {
        return Ok(Vec::new());
    };
    let entries: Vec<SkippedEntry> = serde_json::from_str(text)?;
    let issues = IssueService::new(db);
    let mut skipped = Vec::with_capacity(entries.len());
    for entry in entries {
        let found = match &entry.task {
            Some(key) => issues.find_by_key(message.workspace_id, key).await?,
            None => None,
        };
        skipped.push(match (found, entry.task) {
            (Some(issue), _) => LumiSkipped {
                task: Some(LumiSource {
                    issue_id: issue.id,
                    key: issue.issue_key,
                    title: issue.title,
                }),
                reason: entry.reason,
            },
            (None, Some(key)) => LumiSkipped {
                task: None,
                reason: format!("{key}: {}", entry.reason),
            },
            (None, None) => LumiSkipped {
                task: None,
                reason: entry.reason,
            },
        });
    }
    Ok(skipped)
}
