//! The job spec: everything the runner needs to execute one runner job.

use super::spec_parts::{clone_token, project_repos};
use super::{clone_url, host_path, issued_refresh};
use crate::branches;
use crate::engine::Engine;
use crate::mcp;
use crate::model::{Issue, RunnerJob};
use crate::services::releases::ReleaseHistoryService;
use crate::services::{IssueService, RepoService, RunService, RunnerJobService};
use serde_json::{json, Value};
use uuid::Uuid;

#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
pub(super) async fn build_job_spec(engine: &Engine, job: &RunnerJob) -> anyhow::Result<Value> {
    let repo_id = job
        .repo_id
        .ok_or_else(|| anyhow::anyhow!("job {} names no repository", job.id))?;
    let repo = RepoService::new(&engine.db).get(repo_id).await?;
    let checkout_path = engine
        .db
        .data_dir
        .join("checkouts")
        .join("jobs")
        .join(job.id.to_string());
    let payload: Value = serde_json::from_str(&job.payload).unwrap_or(Value::Null);

    // A pull request job carries the app token that lets the push and the API
    // call be made as the app.
    let pull_request = if job.kind == "watch_checks" {
        Some(json!({
            "number": payload.get("number"),
            "sha": payload.get("sha"),
            "app_token": engine.github_token().await?,
        }))
    } else if job.kind == "review_pr" {
        Some(json!({
            "number": payload.get("number"),
            "verdict": payload.get("verdict"),
            "body": payload.get("body"),
            "app_token": engine.github_token().await?,
        }))
    } else if job.kind == "open_pr" {
        let run_id = payload
            .get("run_id")
            .and_then(|v| v.as_str())
            .and_then(|id| Uuid::parse_str(id).ok());
        match run_id {
            Some(run_id) => {
                let run = RunService::new(&engine.db).find(run_id).await?;
                let issue: Option<Issue> = match run.as_ref() {
                    Some(run) => IssueService::new(&engine.db).find(run.issue_id).await?,
                    None => None,
                };
                let text = match issue.as_ref() {
                    Some(issue) => Some(engine.pull_request_text(issue, run.as_ref()).await?),
                    None => None,
                };
                Some(json!({
                    "run_id": run_id,
                    "number": issue.as_ref().and_then(|i| i.pr_number),
                    "branch": issue
                        .as_ref()
                        .and_then(|i| i.pr_branch.clone())
                        .or_else(|| issue.as_ref().and_then(|i| i.branch_name.clone()))
                        .or_else(|| {
                            issue
                                .as_ref()
                                .map(|i| branches::default_name(&i.issue_key, &i.title))
                        }),
                    "head_revision": run.as_ref().and_then(|r| r.head_revision.clone()),
                    "attempt": run.as_ref().map(|r| r.attempt),
                    "title": text.as_ref().map(|(title, _)| title),
                    "body": text.as_ref().map(|(_, body)| body),
                    "app_token": engine.github_token().await?,
                }))
            }
            None => None,
        }
    } else {
        None
    };

    // Lumi uses the same stored connector resolution as a normal agent run.
    // Credentials are added to the runner spec at claim time, never persisted in
    // the job payload (which also contains the person's question).
    let credential = if job.kind == "lumi" {
        let adapter =
            hulahoop_core::Adapter::parse(payload["adapter"].as_str().unwrap_or_default())
                .ok_or_else(|| anyhow::anyhow!("unknown Lumi adapter"))?;
        let credential = engine
            .agent_credential(adapter, None, payload["model"].as_str())
            .await?;
        RunnerJobService::new(&engine.db)
            .set_issued_login(job.id, issued_refresh(&credential))
            .await?;
        Some(credential.to_spec())
    } else {
        None
    };

    // A fetch of an empty repository makes its first commit as the app.
    let (commit_app_id, commit_app_slug) = if job.kind == "fetch" {
        engine.commit_identity().await?
    } else {
        (None, None)
    };

    Ok(json!({
        "job_id": job.id,
        "credential": credential,
        "commit_app_id": commit_app_id,
        "commit_app_slug": commit_app_slug,
        "mcp_token": lumi_mcp_token(engine, job).await?,
        "kind": job.kind,
        "payload": payload,
        "repo_path": host_path(&repo, &engine.db.data_dir),
        "clone_url": clone_url(&repo),
        "clone_token": clone_token(engine, &repo).await,
        "repo_id": repo.id,
        "vcs": repo.vcs,
        "remote_url": repo.remote_url,
        "environment": repo.environment,
        "checkout_path": checkout_path,
        "artifact_dir": engine.db.data_dir.join("jobs").join(job.id.to_string()),
        "data_dir": engine.db.data_dir,
        "base_bookmark": repo.base_bookmark,
        // Whether a fetch keeps this repository's reference copy, or drops it.
        "reference": !project_repos(engine, Some(repo.project_id)).await?.is_empty(),
        // A fetch never moves the base back behind the revision recorded here: a
        // merge without a pull request records its head before the remote has it.
        "base_revision": repo.base_revision,
        "history_head": history_head(engine, job, repo.id).await?,
        "issue_id": job.issue_id,
        "caller_role": "job",
        "sandbox": engine.sandbox_mode(),
        "pull_request": pull_request,
    }))
}

/// The newest line commit recorded for a fetch's repository, so the runner
/// sends only the commits after it; none for any other job.
async fn history_head(engine: &Engine, job: &RunnerJob, repo_id: Uuid) -> anyhow::Result<Value> {
    if job.kind != "fetch" {
        return Ok(Value::Null);
    }
    let head = ReleaseHistoryService::new(&engine.db).head(repo_id).await?;
    Ok(head.map_or(
        Value::Null,
        |(revision, position)| json!({ "revision": revision, "position": position }),
    ))
}

/// The token a `lumi` job reaches the person tools with; none for any other
/// job. Handed out at claim time, never stored in the payload.
async fn lumi_mcp_token(engine: &Engine, job: &RunnerJob) -> anyhow::Result<Option<String>> {
    if job.kind != "lumi" {
        return Ok(None);
    }
    Ok(Some(mcp::lumi_token(engine, job.id).await?))
}
