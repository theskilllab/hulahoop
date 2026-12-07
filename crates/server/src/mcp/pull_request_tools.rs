//! The tool a run gives its task's pull request a title and description with.

use super::tools::{optional, Args, Kind, Tool, Type, When};
use crate::engine::Engine;
use crate::model::Issue;
use anyhow::Result;
use serde_json::{json, Value};

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "describe_pull_request",
    kind: Kind::Run,
    when: When::Always,
    about: "Give the title and the description of this task's pull request. Call it only when a skill or the repository's instructions set a convention for pull requests; without a call the title is the task's title and the description is the turn's summary. Given, they are used exactly as written.",
    params: &[
        optional(
            "title",
            Type::Text,
            "The whole title, one line, at most 256 characters.",
        ),
        optional(
            "description",
            Type::Text,
            "The whole description in Markdown, at most 65536 characters.",
        ),
    ],
}];

/// `describe_pull_request`.
pub(super) async fn describe(engine: &Engine, issue: &Issue, args: &Args) -> Result<Value> {
    let (title, description) = engine
        .describe_pull_request(issue, args.text("title"), args.text("description"))
        .await?;
    Ok(json!({ "recorded": "pull request", "title": title, "description": description }))
}
