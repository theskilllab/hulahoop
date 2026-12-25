//! What is wrong with a pull request, for a rework turn: failing checks and unresolved review comments.

use super::reading::non_empty;
use crate::engine::Engine;
use crate::github::Github;
use anyhow::Result;
use futures::future;
use hulahoop_core::runspec::{CheckAnnotation, FailingCheck, PullRequestInput, ReviewCommentInput};
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

/// Unresolved review comments. GraphQL knows what is resolved; if it fails the
/// REST comments that still point at a line stand in, resolved or not.
async fn unresolved_comments(
    github: &Github,
    owner: &str,
    repo: &str,
    number: i64,
) -> Result<Vec<ReviewCommentInput>> {
    match github.review_threads(owner, repo, number).await {
        Ok(threads) => Ok(thread_comments(&threads)),
        Err(error) => {
            tracing::warn!("review threads of #{number} unreadable, using comments: {error:#}");
            let comments = github.review_comments(owner, repo, number).await?;
            Ok(rest_comments(&comments))
        }
    }
}

/// The annotations of every failing check run that has some. One that cannot
/// be read leaves its check without them.
async fn annotations_of(
    github: &Github,
    owner: &str,
    repo: &str,
    runs: &[Value],
) -> HashMap<i64, Vec<Value>> {
    let reads = runs
        .iter()
        .filter(|run| is_failing_run(run))
        .filter(|run| run["output"]["annotations_count"].as_i64().unwrap_or(0) > 0)
        .filter_map(|run| run["id"].as_i64())
        .map(|id| async move {
            let notes = github.check_run_annotations(owner, repo, id).await;
            (id, notes)
        });
    let mut out = HashMap::new();
    for (id, notes) in future::join_all(reads).await {
        match notes {
            Ok(notes) => {
                out.insert(id, notes);
            }
            Err(error) => tracing::warn!("annotations of check run {id} unreadable: {error:#}"),
        }
    }
    out
}

/// A finished check run that did not succeed. A run still going has not failed.
fn is_failing_run(run: &Value) -> bool {
    run["status"].as_str() == Some("completed")
        && !matches!(
            run["conclusion"].as_str(),
            Some("success" | "neutral" | "skipped")
        )
}

fn failing_check_run(run: &Value, annotations: &HashMap<i64, Vec<Value>>) -> FailingCheck {
    let notes = run["id"].as_i64().and_then(|id| annotations.get(&id));
    FailingCheck {
        name: run["name"].as_str().unwrap_or_default().to_string(),
        conclusion: run["conclusion"].as_str().unwrap_or_default().to_string(),
        url: non_empty(&run["html_url"]),
        title: non_empty(&run["output"]["title"]),
        summary: non_empty(&run["output"]["summary"]),
        annotations: notes
            .into_iter()
            .flatten()
            .map(|note| CheckAnnotation {
                path: note["path"].as_str().unwrap_or_default().to_string(),
                start_line: note["start_line"].as_i64().unwrap_or(0),
                level: note["annotation_level"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                title: non_empty(&note["title"]),
                message: note["message"].as_str().unwrap_or_default().to_string(),
            })
            .collect(),
    }
}

/// A commit status that failed or errored, as a check.
fn failing_status(status: &Value) -> Option<FailingCheck> {
    let state = status["state"].as_str()?;
    if !matches!(state, "failure" | "error") {
        return None;
    }
    Some(FailingCheck {
        name: status["context"].as_str().unwrap_or_default().to_string(),
        conclusion: state.to_string(),
        url: non_empty(&status["target_url"]),
        title: None,
        summary: non_empty(&status["description"]),
        annotations: Vec::new(),
    })
}

/// Every comment of every unresolved thread. An outdated thread is still open,
/// so its comments stay, at the line they were made on.
fn thread_comments(threads: &[Value]) -> Vec<ReviewCommentInput> {
    threads
        .iter()
        .filter(|thread| thread["isResolved"].as_bool() == Some(false))
        .flat_map(|thread| thread["comments"]["nodes"].as_array().into_iter().flatten())
        .filter_map(|comment| {
            let line = comment["line"]
                .as_i64()
                .or_else(|| comment["originalLine"].as_i64())?;
            Some(ReviewCommentInput {
                path: comment["path"].as_str().unwrap_or_default().to_string(),
                line,
                author: comment["author"]["login"]
                    .as_str()
                    .unwrap_or("ghost")
                    .to_string(),
                body: comment["body"].as_str().unwrap_or_default().to_string(),
                url: non_empty(&comment["url"]),
            })
        })
        .collect()
}

/// REST line comments whose line is still in the diff.
fn rest_comments(comments: &[Value]) -> Vec<ReviewCommentInput> {
    comments
        .iter()
        .filter_map(|comment| {
            Some(ReviewCommentInput {
                path: comment["path"].as_str().unwrap_or_default().to_string(),
                line: comment["line"].as_i64()?,
                author: comment["user"]["login"]
                    .as_str()
                    .unwrap_or("ghost")
                    .to_string(),
                body: comment["body"].as_str().unwrap_or_default().to_string(),
                url: non_empty(&comment["html_url"]),
            })
        })
        .collect()
}

/// The section, or `None` when there is nothing to fix.
fn feedback_from(
    pull: &Value,
    runs: &[Value],
    combined: &Value,
    annotations: &HashMap<i64, Vec<Value>>,
    comments: Vec<ReviewCommentInput>,
) -> Option<PullRequestInput> {
    let statuses = combined["statuses"].as_array().into_iter().flatten();
    let checks: Vec<FailingCheck> = runs
        .iter()
        .filter(|run| is_failing_run(run))
        .map(|run| failing_check_run(run, annotations))
        .chain(statuses.filter_map(failing_status))
        .collect();
    if checks.is_empty() && comments.is_empty() {
        return None;
    }
    Some(PullRequestInput {
        number: pull["number"].as_i64().unwrap_or_default(),
        url: pull["html_url"].as_str().unwrap_or_default().to_string(),
        head_sha: pull["head"]["sha"].as_str().unwrap_or_default().to_string(),
        checks,
        comments,
        omitted_checks: 0,
        omitted_comments: 0,
    })
}

impl Engine {
    /// What is wrong with a pull request, for the input of a rework turn:
    /// checks that are not passing (with their annotations) and unresolved
    /// review comments, bots included. `None` when nothing is wrong or the
    /// task's repository is not on GitHub. An error means GitHub could not be
    /// read; the caller decides whether that matters.
    pub async fn pull_request_feedback(
        &self,
        repo_id: Uuid,
        number: i64,
    ) -> Result<Option<PullRequestInput>> {
        let Some(repo) = self.linked_repo(repo_id).await? else {
            return Ok(None);
        };
        self.read_github(&repo, |github| {
            let (o, r) = (repo.owner.clone(), repo.name.clone());
            async move {
                let pull = github.pull(&o, &r, number).await?;
                let head = pull["head"]["sha"].as_str().unwrap_or_default();
                let (runs, combined, comments) = futures::try_join!(
                    github.check_runs(&o, &r, head),
                    github.combined_status(&o, &r, head),
                    unresolved_comments(&github, &o, &r, number),
                )?;
                let annotations = annotations_of(&github, &o, &r, &runs).await;
                Ok(feedback_from(
                    &pull,
                    &runs,
                    &combined,
                    &annotations,
                    comments,
                ))
            }
        })
        .await
    }
}
