//! The `updates` person tool: what changed in a workspace since a given time.

use super::tools::Args;
use crate::db;
use crate::engine::Engine;
use crate::services::{IssueService, RunService};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// How many rows each list in `updates` carries at most.
const UPDATES_LIMIT: i64 = 100;

/// What changed in `workspace` since the `since` argument. Moves and finished
/// runs are deltas; waiting questions and ready pull requests are state.
pub(super) async fn updates(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let since = args.given("since");
    if chrono::DateTime::parse_from_rfc3339(since).is_err() {
        bail!("since is an RFC 3339 time, such as 2026-01-31T09:00:00Z");
    }
    let now = db::now_rfc3339();
    let issues = IssueService::new(&engine.db);
    let moved = issues.moved_since(workspace, since, UPDATES_LIMIT).await?;
    let finished = RunService::new(&engine.db)
        .ended_since(workspace, since, UPDATES_LIMIT)
        .await?;
    let waiting = issues.waiting_on_a_person(workspace, UPDATES_LIMIT).await?;
    let ready = issues.ready_for_review(workspace, UPDATES_LIMIT).await?;
    let after =
        |at: &Option<String>| -> Result<bool> {
            let Some(at) = at else { return Ok(false) };
            Ok(chrono::DateTime::parse_from_rfc3339(at)?
                > chrono::DateTime::parse_from_rfc3339(since)?)
        };
    let mut questions = Vec::new();
    for (key, id, title, question, asked_at) in waiting {
        let new = after(&asked_at)?;
        questions.push(
            json!({ "key": key, "id": id, "title": title, "question": question,
                               "asked_at": asked_at, "new": new }),
        );
    }
    let mut pulls = Vec::new();
    for (key, id, title, number, url, at) in ready {
        let new = after(&at)?;
        pulls.push(
            json!({ "key": key, "id": id, "title": title, "number": number, "url": url,
                           "since": at, "new": new }),
        );
    }
    Ok(json!({
        "now": now,
        "tasks_moved": moved.into_iter().map(|(key, id, title, from, to, actor, at)| {
            json!({ "key": key, "id": id, "title": title, "from": from, "to": to, "actor": actor, "at": at })
        }).collect::<Vec<_>>(),
        "runs_finished": finished.into_iter().map(|(id, task, agent, status, error, finished_at)| {
            json!({ "id": id, "task": task, "agent": agent, "status": status, "error": error,
                    "finished_at": finished_at })
        }).collect::<Vec<_>>(),
        "questions_waiting": questions,
        "pull_requests_ready": pulls,
    }))
}
