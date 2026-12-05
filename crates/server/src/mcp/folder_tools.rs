//! The tool a run asks for a folder on the runner's machine with. A folder
//! widens the sandbox, so a run cannot record one itself: the ask becomes the
//! turn's question and a person decides it in the repository's row.

use super::run_tools::QUESTION_MAX_BYTES;
use super::tools::{optional, required, Args, Kind, Tool, Type, When};
use crate::engine::Engine;
use crate::model::{Repo, Run};
use crate::services::repos::tool_folders::{Asked, Asking, ToolFolder};
use crate::services::{RepoService, RunService};
use anyhow::{anyhow, bail, Result};
use hulahoop_core::environment;
use serde_json::{json, Value};

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "ask_for_folder",
    kind: Kind::Run,
    when: When::Always,
    about: "Ask a person to let this repository's runs read a folder on the runner's machine, such as where a tool the setup command needs is installed. Ends the turn as a question unless the folder was asked for before; the folder is read-only and reaches the next run once an owner approves it.",
    params: &[
        required("path", Type::Text, "The folder, as an absolute path on the runner's machine."),
        required("why", Type::Text, "Why runs need it, at most 500 bytes."),
        optional("on_path", Type::Text, "Sub-folders of it that go on the run's PATH, one per line; `.` is the folder itself."),
    ],
}];

/// `ask_for_folder`.
pub(super) async fn ask(engine: &Engine, run: &Run, args: &Args) -> Result<Value> {
    let repos = RepoService::new(&engine.db);
    let Some(repo_id) = run.repo_id else {
        bail!("this run has no repository");
    };
    let repo = repos.get(repo_id).await?;
    check_environment(&repo)?;
    let asked = Asked {
        path: args.given("path").trim().to_string(),
        on_path: args
            .text("on_path")
            .unwrap_or("")
            .lines()
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_string)
            .collect(),
        why: args.given("why").to_string(),
        run_id: run.id,
        issue_id: run.issue_id,
    };
    let path = asked.path.clone();
    let mut pending = repos.pending_asked_by(run.id).await?;
    match repos.ask_for_folder(repo_id, asked).await? {
        Asking::New(folder) => {
            pending.push(folder.clone());
            let question = question(&repo, &pending);
            if question.len() > QUESTION_MAX_BYTES {
                repos.remove_tool_folder(folder.id).await?;
                bail!("the question naming every folder this run asked for would pass {QUESTION_MAX_BYTES} bytes");
            }
            RunService::new(&engine.db)
                .record_question(run.id, &question)
                .await?;
            Ok(json!({
                "recorded": "question",
                "folder": { "path": folder.path, "state": "pending" },
                "takes_effect": "when the turn ends",
            }))
        }
        Asking::Waiting => Ok(json!({ "folder": { "path": path, "state": "pending" } })),
        Asking::Approved => Ok(json!({ "folder": { "path": path, "state": "approved" } })),
        Asking::Refused => bail!("a person refused the folder `{path}` for this repository"),
    }
}

fn check_environment(repo: &Repo) -> Result<()> {
    let name = repo
        .environment
        .as_deref()
        .ok_or_else(|| anyhow!("this repository's environment is not recorded yet"))?;
    if !environment::kind(name).is_some_and(|kind| kind.records_tools) {
        bail!("a repository in the `{name}` environment records no tool folders");
    }
    Ok(())
}

/// The run's question: every folder it asked for that waits for a person.
fn question(repo: &Repo, folders: &[ToolFolder]) -> String {
    let lines: Vec<String> = folders.iter().map(folder_line).collect();
    format!(
        "May runs in the repository `{}` read this folder on the runner's machine?\n\n{}\n\n\
         An owner approves or refuses it in the repository's row, under Projects. \
         The task resumes once every folder asked here is decided.",
        repo.name,
        lines.join("\n")
    )
}

fn folder_line(folder: &ToolFolder) -> String {
    if folder.on_path.is_empty() {
        return format!("- `{}`: {}", folder.path, folder.why);
    }
    let entries: Vec<String> = folder
        .on_path
        .iter()
        .map(|entry| format!("`{entry}`"))
        .collect();
    format!(
        "- `{}` (on PATH: {}): {}",
        folder.path,
        entries.join(", "),
        folder.why
    )
}
