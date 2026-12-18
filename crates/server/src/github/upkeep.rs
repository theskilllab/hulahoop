//! The GitHub calls behind the two pull request actions: how far a branch is
//! behind its base, which workflow runs of a commit failed, reading one run,
//! re-running a run's failed jobs and merging the base into a pull request's branch.

use super::{Github, GithubError, MAX_PAGES};
use anyhow::Result;
use reqwest::Method;
use serde_json::{json, Value};

/// The conclusions of a completed workflow run that "Re-run failed jobs"
/// accepts.
const RERUNNABLE: [&str; 4] = ["failure", "cancelled", "timed_out", "startup_failure"];

/// A workflow run that failed, and the attempt that did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailedRun {
    pub id: i64,
    pub attempt: i64,
}

/// A workflow run as read on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowRun {
    pub attempt: i64,
    pub completed: bool,
}

/// A run's `run_attempt`; GitHub leaves it out of runs older than re-runs.
fn attempt_of(run: &Value) -> i64 {
    run["run_attempt"].as_i64().unwrap_or(1)
}

impl Github {
    /// How many commits `base_ref` has that `head_sha` lacks, or `None` when
    /// GitHub does not know one of them (404).
    pub async fn behind_by(
        &self,
        owner: &str,
        repo: &str,
        base_ref: &str,
        head_sha: &str,
    ) -> Result<Option<i64>> {
        // One commit per page is enough: only the counts are read.
        let query = [("per_page", "1".to_string())];
        let path = format!("/repos/{owner}/{repo}/compare/{base_ref}...{head_sha}");
        match self.get(&path, &query).await {
            Ok(body) => Ok(body["behind_by"].as_i64()),
            Err(error) if GithubError::of(&error).and_then(|e| e.status) == Some(404) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The completed workflow runs on `head_sha` that failed, in GitHub's
    /// order.
    pub async fn failed_workflow_runs(
        &self,
        owner: &str,
        repo: &str,
        head_sha: &str,
    ) -> Result<Vec<FailedRun>> {
        let runs = self
            .list(
                &format!("/repos/{owner}/{repo}/actions/runs"),
                &[("head_sha", head_sha.to_string())],
                Some("workflow_runs"),
                MAX_PAGES,
            )
            .await?;
        Ok(runs
            .iter()
            .filter(|run| run["status"].as_str() == Some("completed"))
            .filter(|run| {
                run["conclusion"]
                    .as_str()
                    .is_some_and(|conclusion| RERUNNABLE.contains(&conclusion))
            })
            .filter_map(|run| {
                Some(FailedRun {
                    id: run["id"].as_i64()?,
                    attempt: attempt_of(run),
                })
            })
            .collect())
    }

    /// One workflow run: whether it has completed, and on which attempt.
    pub async fn workflow_run(&self, owner: &str, repo: &str, run_id: i64) -> Result<WorkflowRun> {
        let run = self
            .get(&format!("/repos/{owner}/{repo}/actions/runs/{run_id}"), &[])
            .await?;
        Ok(WorkflowRun {
            attempt: attempt_of(&run),
            completed: run["status"].as_str() == Some("completed"),
        })
    }

    /// Asks GitHub Actions to run the failed jobs of one workflow run again.
    pub async fn rerun_failed_jobs(&self, owner: &str, repo: &str, run_id: i64) -> Result<()> {
        self.send(
            Method::POST,
            &format!("/repos/{owner}/{repo}/actions/runs/{run_id}/rerun-failed-jobs"),
            &[],
            None,
        )
        .await?;
        Ok(())
    }

    /// Asks GitHub to merge the base branch into a pull request's branch.
    /// `expected_head_sha` pins it to the head the person saw: GitHub refuses
    /// when commits were pushed since. GitHub answers 202 and moves the head
    /// a little later.
    pub async fn update_branch(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
        expected_head_sha: &str,
    ) -> Result<()> {
        self.send(
            Method::PUT,
            &format!("/repos/{owner}/{repo}/pulls/{number}/update-branch"),
            &[],
            Some(&json!({ "expected_head_sha": expected_head_sha })),
        )
        .await?;
        Ok(())
    }
}
