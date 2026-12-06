//! The tool a run records how its repository is set up with: the
//! environment and the two commands the runner runs for every later run.

use super::tools::{optional, required, Args, Kind, Tool, Type, When};
use crate::engine::Engine;
use crate::model::Run;
use crate::services::repos::onboarding::Found;
use crate::services::RepoService;
use anyhow::{bail, Result};
use hulahoop_core::environment;
use serde_json::{json, Value};
use std::path::{Component, Path};

/// The most files a recording may name.
const FILES_MAX: usize = 20;

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "record_repository",
    kind: Kind::Run,
    when: When::Always,
    about: "Record how this repository is set up: its environment and the two commands the runner runs for every later run. Call it after you tried them. A value a person set is kept and returned.",
    params: &[
        required("environment", Type::Text, "The runner environment the repository's tools come from, by name, such as flake or host."),
        required("setup", Type::Text, "The exact shell text run before an agent starts; empty when there is none."),
        required("format", Type::Text, "The exact shell text run on the tree after an agent ends; empty when there is none."),
        optional("files", Type::Text, "Repository files the commands depend on, one per line."),
    ],
}];

/// `record_repository`.
pub(super) async fn record(engine: &Engine, run: &Run, args: &Args) -> Result<Value> {
    let Some(repo_id) = run.repo_id else {
        bail!("this run has no repository");
    };
    let found = Found {
        environment: known_environment(args.given("environment").trim())?,
        setup: args.given("setup").to_string(),
        format: args.given("format").to_string(),
        files: files(args.text("files").unwrap_or(""))?,
    };
    let repos = RepoService::new(&engine.db);
    let kept = repos.record_found(repo_id, &found, run.id).await?;
    let repo = repos.get(repo_id).await?;
    let kept: Vec<Value> = kept
        .into_iter()
        .map(|kept| json!({ "field": kept.field, "value": kept.value, "why": "a person set it" }))
        .collect();
    Ok(json!({
        "recorded": {
            "environment": repo.environment,
            "setup_command": repo.setup_command,
            "format_command": repo.format_command,
        },
        "kept": kept,
    }))
}

fn known_environment(name: &str) -> Result<String> {
    if environment::kind(name).is_none() {
        let known: Vec<&str> = environment::kinds().iter().map(|kind| kind.name).collect();
        bail!(
            "unknown environment `{name}`; it is one of: {}",
            known.join(", ")
        );
    }
    Ok(name.to_string())
}

/// The files named one per line. Each stays inside the repository: relative,
/// with no `..`, since a run that changes one is flagged for review.
fn files(text: &str) -> Result<Vec<String>> {
    let files: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    if files.len() > FILES_MAX {
        bail!("name at most {FILES_MAX} files");
    }
    for file in &files {
        let inside = Path::new(file)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if !inside {
            bail!("`{file}` is not a path inside the repository");
        }
    }
    Ok(files)
}
