//! The parts of a spec: reference repositories, the pull request, files, plan and comments.

use super::{clone_url, host_path, issued_refresh};
use crate::connectors::Credential;
use crate::engine::Engine;
use crate::github::TokenScope;
use crate::model::{Issue, Repo, Run};
use crate::services::comments::Said;
use crate::services::{ArtifactService, CommentService, RepoService, RunService};
use hulahoop_core::runspec::{
    CommentInput, FileInput, PlanInput, PullRequestInput, MAX_RUN_COMMENTS,
};
use serde_json::{json, Value};
use std::fs;
use std::path;
use uuid::Uuid;

/// The repositories of `project` that every run of it reads as reference
/// copies, oldest first: all of them when there are two or more, else none.
pub(super) async fn project_repos(
    engine: &Engine,
    project: Option<Uuid>,
) -> anyhow::Result<Vec<Repo>> {
    let Some(project) = project else {
        return Ok(vec![]);
    };
    let repos = RepoService::new(&engine.db).of_project(project).await?;
    Ok(if repos.len() >= 2 { repos } else { vec![] })
}

/// The envelope's `project_repos`: what the runner needs to fetch each mirror
/// and keep its reference copy.
pub(super) async fn project_repos_envelope(
    engine: &Engine,
    repos: &[Repo],
    own: Option<Uuid>,
) -> Vec<Value> {
    let mut entries = Vec::with_capacity(repos.len());
    for repo in repos {
        entries.push(json!({
            "repo_id": repo.id,
            "name": repo.name,
            "repo_path": host_path(repo, &engine.db.data_dir),
            "clone_url": clone_url(repo),
            "clone_token": clone_token(engine, repo).await,
            "base_bookmark": repo.base_bookmark,
            "own": Some(repo.id) == own,
        }));
    }
    entries
}

pub(super) async fn clone_token(engine: &Engine, repo: &Repo) -> Option<String> {
    engine.repo_token(repo, &TokenScope::clone()).await
}

/// What GitHub says is wrong with the task's pull request. Best effort: a
/// GitHub outage costs the run this section, never the claim.
pub(super) async fn run_pull_request(
    engine: &Engine,
    issue: &Issue,
    run: &Run,
) -> Option<PullRequestInput> {
    let (repo_id, number) = (run.repo_id?, issue.pr_number?);
    match engine.pull_request_feedback(repo_id, number).await {
        Ok(feedback) => feedback,
        Err(error) => {
            tracing::warn!(issue = %issue.id, "pull request feedback unavailable: {error:#}");
            None
        }
    }
}

/// Write down what a run was given, once, at its first claim: the billing a
/// cost report reads, the connector its plan usage counts against (none when
/// the run fell back to the host login), and the credential the run page
/// shows. A re-read spec must resolve to the same
/// billing, or the run would be billed as one thing and paid as another.
/// The run row says what the spec told the runner, so the card can warn while the
/// sandbox is off even before the runner reports its own fingerprint.
pub(super) async fn record_sandbox(engine: &Engine, run: &Run) -> anyhow::Result<()> {
    RunService::new(&engine.db)
        .set_sandbox_while_running(run.id, engine.sandbox_mode())
        .await
}

pub(super) async fn record_credential(
    engine: &Engine,
    run: &Run,
    credential: &Credential,
) -> anyhow::Result<()> {
    let billing = credential.billing();
    if run
        .billing_source
        .as_deref()
        .is_some_and(|previous| previous != billing)
    {
        anyhow::bail!("run credential billing source changed after claim");
    }
    // Every claim issues the login it builds, so only that one can be handed
    // back: a re-claim after the row was replaced issues the new row.
    RunService::new(&engine.db)
        .set_issued_login(run.id, issued_refresh(credential))
        .await?;
    if run.billing_source.is_some() {
        return Ok(());
    }
    let used = credential
        .entry
        .filter(|_| !credential.is_empty())
        .map(|entry| entry.id);
    RunService::new(&engine.db)
        .set_billing(run.id, billing, used, credential.source())
        .await
}

/// The task's files, as paths into the artifact store the runner can read.
pub(super) async fn run_files(engine: &Engine, issue_id: Uuid) -> anyhow::Result<Vec<FileInput>> {
    let artifacts = ArtifactService::new(&engine.db);
    Ok(artifacts
        .files_of_issue(issue_id)
        .await?
        .into_iter()
        .map(|file| FileInput {
            id: file.id,
            path: artifacts.task_file_path(&file),
            title: file.title,
            filename: file.filename,
        })
        .collect())
}

/// The artifacts of the task's project, as paths the run can read: each file
/// an artifact holds, where the artifact store keeps it, and each document's
/// text written into the run's own directory. A task's own files and plan are
/// not repeated here. A task without a project has none.
pub(super) async fn run_project_files(
    engine: &Engine,
    issue: &Issue,
    run_dir: &path::Path,
) -> anyhow::Result<Vec<FileInput>> {
    let Some(project) = issue.project_id else {
        return Ok(Vec::new());
    };
    let artifacts = ArtifactService::new(&engine.db).of_project(project).await?;
    let mut out = Vec::new();
    for artifact in artifacts {
        if !artifact.content.trim().is_empty() {
            let directory = run_dir.join("project");
            let path = directory.join(format!("{}.md", artifact.id));
            // Best effort: a document that cannot be written is left out, and
            // the run goes on with the rest.
            if fs::create_dir_all(&directory).is_ok() && fs::write(&path, &artifact.content).is_ok()
            {
                out.push(FileInput {
                    id: artifact.id,
                    title: artifact.title.clone(),
                    filename: format!("{}.md", artifact.title),
                    path,
                });
            }
        }
        let files = ArtifactService::new(&engine.db).files(artifact.id).await?;
        for file in files {
            out.push(FileInput {
                id: file.id,
                title: artifact.title.clone(),
                path: ArtifactService::new(&engine.db).file_path(&file),
                filename: file.filename,
            });
        }
    }
    Ok(out)
}

/// The task's plan artifact, read at claim time so a person's edit is what the
/// next turn gets.
pub(crate) async fn run_plan(engine: &Engine, issue_id: Uuid) -> anyhow::Result<Option<PlanInput>> {
    let plan = ArtifactService::new(&engine.db)
        .plan_of_issue(issue_id)
        .await?;
    // A plan a person cleared is no plan: it would be binding and say nothing.
    Ok(plan
        .filter(|plan| !plan.content.trim().is_empty())
        .map(|plan| PlanInput {
            id: plan.id,
            title: plan.title,
            author: plan.author,
            updated_at: plan.updated_at.to_rfc3339(),
            content: plan.content,
        }))
}

/// What people and Lumi said since the previous turn on this task started.
/// Agent comments are left out: the parent run already hands its message
/// over, and server notes describe the app, not the work. The most recent
/// comments win when there are many, and they read oldest first.
pub(crate) async fn run_comments(
    engine: &Engine,
    issue_id: Uuid,
    run_id: Uuid,
) -> anyhow::Result<Vec<CommentInput>> {
    let since = RunService::new(&engine.db)
        .last_start_before(issue_id, run_id)
        .await?;
    let rows = CommentService::new(&engine.db)
        .from_people_since(issue_id, since.as_deref(), MAX_RUN_COMMENTS as i64)
        .await?;
    let mut comments = Vec::with_capacity(rows.len());
    for Said {
        author_type,
        author_id,
        body,
        created_at,
        ..
    } in rows.into_iter().rev()
    {
        comments.push(CommentInput {
            author: engine
                .author_name(&author_type, author_id.as_deref())
                .await?,
            body,
            created_at,
        });
    }
    Ok(comments)
}
