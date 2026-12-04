//! The tool a run names its task's pull request branch with.

use super::tools::{required, Args, Kind, Tool, Type, When};
use crate::engine::Engine;
use crate::model::Issue;
use anyhow::Result;
use serde_json::{json, Value};

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "name_branch",
    kind: Kind::Run,
    when: When::Always,
    about: "Name the branch this task's pull request is opened from. Call it only when a skill or the repository's instructions set a branch naming convention; without a call the name is the task's key and title.",
    params: &[required(
        "name",
        Type::Text,
        "The whole branch name, following the convention, such as feat/hul-95-repository-line.",
    )],
}];

/// `name_branch`.
pub(super) async fn name(engine: &Engine, issue: &Issue, args: &Args) -> Result<Value> {
    let name = engine.name_branch(issue, args.given("name")).await?;
    Ok(json!({ "recorded": "branch", "name": name }))
}
