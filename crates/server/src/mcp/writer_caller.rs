//! What a release's notes writer may call: five tools that read, only about
//! the tasks its job was given, and only up to its cap on calls. Every other
//! call is refused before its handler runs, so the writer changes nothing.

use super::lumi_caller::{LumiAsk, Origin};
use super::tools::Args;
use crate::engine::Engine;
use crate::services::{IssueService, McpCallService, RunnerJobService};
use anyhow::Result;
use serde_json::Value;
use uuid::Uuid;

/// The tools the writer is offered. `read_task` must stay: the runner checks
/// for it before a Lumi job starts.
pub(super) const WRITER_TOOLS: [&str; 5] = [
    "list_releases",
    "read_release",
    "preview_release",
    "read_task",
    "read_comments",
];
/// The tools that name one task.
const TASK_TOOLS: [&str; 2] = ["read_task", "read_comments"];

const ONLY_READS: &str = "the notes writer only reads releases and tasks";
const READ_ENOUGH: &str = "you have read enough; write the notes now from what you have read";
const NOT_IN_THE_NOTES: &str = "this task is not in the notes";

/// Whether `ask`'s token lists the tool `name`.
pub(super) fn lists(ask: &LumiAsk, name: Option<&str>) -> bool {
    ask.origin != Origin::ReleaseNotes || name.is_some_and(|name| WRITER_TOOLS.contains(&name))
}

/// Why the writer may not make this call, if it may not. Any other caller
/// is never refused here.
pub(super) async fn refusal(
    engine: &Engine,
    user: Uuid,
    ask: &LumiAsk,
    tool: &str,
    args: &Args,
) -> Result<Option<&'static str>> {
    if ask.origin != Origin::ReleaseNotes {
        return Ok(None);
    }
    if !WRITER_TOOLS.contains(&tool) {
        return Ok(Some(ONLY_READS));
    }
    let Some(job) = RunnerJobService::new(&engine.db).find(ask.job).await? else {
        return Ok(Some(ONLY_READS));
    };
    let payload: Value = serde_json::from_str(&job.payload).unwrap_or(Value::Null);
    let notes = &payload["release_notes"];
    let max_calls = notes["max_calls"].as_i64().unwrap_or_default();
    let calls = McpCallService::new(&engine.db)
        .calls_of_job(ask.job)
        .await?;
    if calls >= max_calls {
        return Ok(Some(READ_ENOUGH));
    }
    if !TASK_TOOLS.contains(&tool) {
        return Ok(None);
    }
    let given: Vec<&str> = notes["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let named = IssueService::new(&engine.db)
        .named_for(user, args.given("task").trim())
        .await?;
    let ticked = !named.is_empty()
        && named
            .iter()
            .all(|id| given.contains(&id.to_string().as_str()));
    Ok((!ticked).then_some(NOT_IN_THE_NOTES))
}
