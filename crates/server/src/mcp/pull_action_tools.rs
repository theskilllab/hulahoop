//! The person tools for a task's pull request: re-run its failed checks and
//! update its branch from the base. They call the engine methods the app's
//! buttons call, with the same refusals.

use super::person_tools::task;
use super::tools::{Args, Kind, Tool, When, TASK};
use super::Touched;
use crate::engine::Engine;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "rerun_failed_checks",
        kind: Kind::Person,
        when: When::Always,
        about: "Ask GitHub Actions to run the failed checks of the newest commit on a task's pull request again, with your GitHub token. Refused unless CI is failing.",
        params: &[TASK],
    },
    Tool {
        name: "update_branch",
        kind: Kind::Person,
        when: When::Always,
        about: "Merge the base branch into a task's pull request branch on GitHub, with your GitHub token. Refused while an agent works on the task or its newest work is not pushed yet.",
        params: &[TASK],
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
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    let pull = engine
        .task_pull_request(&issue)
        .await?
        .ok_or_else(|| anyhow!("{} has no pull request", issue.issue_key))?;
    let acted = match tool {
        "rerun_failed_checks" => {
            engine
                .rerun_failed_checks(pull.repo_id, pull.number)
                .await?
        }
        "update_branch" => {
            engine
                .update_pull_request_branch(pull.repo_id, pull.number)
                .await?
        }
        other => bail!("no pull request action {other}"),
    };
    Ok(json!({ "key": issue.issue_key, "pull_request": acted.upkeep_json() }))
}
