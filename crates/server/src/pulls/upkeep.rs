//! Keeping a pull request's branch healthy: re-running its failed checks and
//! merging its base branch into it. Both are the person's own act, with their
//! token and on GitHub first, as review and merge are. Neither moves the
//! linked task, starts a run or writes a comment; both write the cached row at
//! once so the list shows what happened.

use super::detail::Fresh;
use super::{CiState, LinkedRepo, MergeableState, PullRequest, NO_TOKEN_REASON};
use crate::engine::Engine;
use crate::github::{Github, GithubError};
use crate::model::Issue;
use crate::services::pull_requests::CachedPull;
use crate::services::{IssueService, PullRequestService, RunService, RunnerJobService};
use anyhow::{anyhow, bail, Error, Result};
use chrono::Utc;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time;
use uuid::Uuid;

/// How long an update waits between reads of a head GitHub has not moved yet.
const HEAD_WAIT: Duration = Duration::from_secs(1);
/// How many times an update reads the head before leaving it to the sync.
const HEAD_READS: usize = 10;

/// What a read asked GitHub this time; `None` keeps what the row has.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct AskedNow {
    pub(super) ci: Option<CiState>,
    pub(super) mergeable: Option<MergeableState>,
    pub(super) behind_by: Option<i64>,
}

impl AskedNow {
    /// The count behind the base to store: none once closed or merged, the
    /// one asked now, else the cached one while the head has not moved.
    pub(super) fn behind_by_to_store(
        &self,
        open: bool,
        head: &str,
        before: Option<&CachedPull>,
    ) -> Option<i64> {
        if !open {
            return None;
        }
        self.behind_by.or_else(|| {
            before
                .filter(|row| row.head_sha == head)
                .and_then(|row| row.behind_by)
        })
    }
}

/// Which of re-run and update an open pull request offers:
/// `(can_rerun_checks, can_update_branch)`. A conflicting branch is still
/// offered the update; GitHub refuses it with its reason.
pub(super) fn offered(
    open: bool,
    merged: bool,
    ci: CiState,
    behind_by: Option<i64>,
) -> (bool, bool) {
    let live = open && !merged;
    (
        live && ci == CiState::Failing,
        live && behind_by.is_some_and(|behind| behind > 0),
    )
}

/// GitHub's own reason for a refusal. It follows the wording of
/// `Github::send`, whose message is "GitHub refused <call> (<status>):
/// <reason>"; an error without a status is given whole.
pub(crate) fn github_said(error: &Error) -> String {
    match GithubError::of(error) {
        Some(github) if github.status.is_some() => match github.message.split_once("): ") {
            Some((_, reason)) => reason.to_string(),
            None => github.message.clone(),
        },
        _ => format!("{error:#}"),
    }
}

/// A refusal GitHub gives when the token may not run Actions; a rate limit is
/// not one.
fn lacks_permission(error: &Error) -> bool {
    matches!(
        GithubError::of(error).and_then(|e| e.status),
        Some(403 | 404)
    ) && GithubError::rate_limit(error).is_none()
}

fn rerun_refused(repo: &LinkedRepo, number: i64, error: &Error) -> Error {
    let said = github_said(error);
    if lacks_permission(error) {
        return anyhow!(
            "Your GitHub token may not re-run checks in {}. A fine-grained token needs the repository permission \"Actions: Read and write\"; a classic token needs the \"repo\" scope. Change the token on GitHub, then press again. GitHub said: {said}",
            repo.full_name()
        );
    }
    anyhow!("GitHub refused to re-run the checks on #{number}: {said}")
}

fn update_refused(pull: &PullRequest, error: &Error) -> Error {
    let conflict = if pull.mergeable == MergeableState::Conflicting {
        " Resolving a conflict is an agent's job: request changes on the task."
    } else {
        ""
    };
    anyhow!(
        "GitHub refused to update #{} from {}: {}{conflict}",
        pull.number,
        pull.base_ref,
        github_said(error)
    )
}

/// The gate's sentence for a merged or closed pull request, which neither
/// action is offered on.
fn closed(fresh: &Fresh) -> Option<String> {
    let pull = &fresh.pull_request;
    (pull.merged || pull.state != "open")
        .then(|| fresh.gate.merge_blocked_reason.clone())
        .flatten()
}

impl PullRequest {
    /// The pull request as the person tools answer with it.
    pub fn upkeep_json(&self) -> Value {
        json!({
            "number": self.number,
            "url": self.url,
            "head": self.head_sha,
            "ci": self.ci_state.as_str().to_lowercase(),
            "behind_by": self.behind_by,
        })
    }
}

impl Engine {
    /// The cached pull request of a task, when it has one.
    pub async fn task_pull_request(&self, issue: &Issue) -> Result<Option<PullRequest>> {
        match (issue.repo_id, issue.pr_number) {
            (Some(repo_id), Some(number)) => self.load_pull(repo_id, number).await,
            _ => Ok(None),
        }
    }

    /// How far the base branch is ahead of `pull`'s head, as asked now. A
    /// failed compare is logged and reads as not asked; a rate limit stops the
    /// caller, as every other read does.
    pub(super) async fn read_behind_by(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        pull: &Value,
    ) -> Result<Option<i64>> {
        let base = pull["base"]["ref"].as_str().unwrap_or_default();
        let head = pull["head"]["sha"].as_str().unwrap_or_default();
        if base.is_empty() || head.is_empty() {
            return Ok(None);
        }
        match github.behind_by(&repo.owner, &repo.name, base, head).await {
            Ok(behind) => Ok(behind),
            Err(error) if GithubError::rate_limit(&error).is_some() => Err(error),
            Err(error) => {
                let number = pull["number"].as_i64();
                tracing::warn!(repo = %repo.full_name(), ?number, "could not compare with the base branch: {error:#}");
                Ok(None)
            }
        }
    }

    async fn upkeep_client(&self, repo_id: Uuid) -> Result<(LinkedRepo, Github, String)> {
        let repo = self
            .linked_repo(repo_id)
            .await?
            .ok_or_else(|| anyhow!("no linked GitHub repository has id {repo_id}"))?;
        let Some((github, login)) = self.personal_github().await? else {
            bail!("{NO_TOKEN_REASON}");
        };
        Ok((repo, github, login))
    }

    /// Asks GitHub Actions to run the failed jobs of the newest commit again,
    /// one request per failed workflow run, stopping at the first refusal.
    /// The row reads CI as running once any was accepted.
    pub async fn rerun_failed_checks(&self, repo_id: Uuid, number: i64) -> Result<PullRequest> {
        let (repo, github, login) = self.upkeep_client(repo_id).await?;
        let fresh = self
            .fresh_pull(&github, &repo, number, Some(&login))
            .await?;
        if let Some(reason) = closed(&fresh) {
            bail!("{reason}");
        }
        match fresh.pull_request.ci_state {
            CiState::Failing => {}
            CiState::Running => bail!("CI is still running on #{number}"),
            _ => bail!("CI is not failing on #{number}"),
        }
        let (o, r) = (repo.owner.as_str(), repo.name.as_str());
        let runs = github
            .failed_workflow_runs(o, r, &fresh.pull_request.head_sha)
            .await
            .map_err(|error| rerun_refused(&repo, number, &error))?;
        if runs.is_empty() {
            bail!("The failing checks on #{number} were not run by GitHub Actions, so GitHub cannot run them again from here.");
        }
        let head = fresh.pull_request.head_sha.as_str();
        let pulls = PullRequestService::new(&self.db);
        let mut accepted = false;
        let mut refused = None;
        for run in runs {
            match github.rerun_failed_jobs(o, r, run.id).await {
                Ok(()) => {
                    // Remembered at once, so a later refusal loses nothing.
                    pulls
                        .remember_rerun(repo_id, number, head, (run.id, run.attempt), Utc::now())
                        .await?;
                    accepted = true;
                }
                Err(error) => {
                    refused = Some(rerun_refused(&repo, number, &error));
                    break;
                }
            }
        }
        if accepted {
            pulls
                .mark_ci_running(repo_id, number, CiState::Running.as_str())
                .await?;
        }
        if let Some(refusal) = refused {
            return Err(refusal);
        }
        self.load_pull(repo_id, number)
            .await?
            .ok_or_else(|| anyhow!("pull request #{number} vanished from the cache"))
    }

    /// Asks GitHub to merge the base branch into the pull request's branch,
    /// then reads the moved head into the row.
    pub async fn update_pull_request_branch(
        &self,
        repo_id: Uuid,
        number: i64,
    ) -> Result<PullRequest> {
        self.update_branch_waiting(repo_id, number, HEAD_WAIT).await
    }

    /// [`Self::update_pull_request_branch`], waiting `wait` between reads of
    /// a head that has not moved yet.
    pub(crate) async fn update_branch_waiting(
        &self,
        repo_id: Uuid,
        number: i64,
        wait: Duration,
    ) -> Result<PullRequest> {
        let (repo, github, login) = self.upkeep_client(repo_id).await?;
        if let Some(reason) = self.update_block(repo_id, number).await? {
            bail!("{reason}");
        }
        let fresh = self
            .fresh_pull(&github, &repo, number, Some(&login))
            .await?;
        if let Some(reason) = closed(&fresh) {
            bail!("{reason}");
        }
        let pull = &fresh.pull_request;
        if pull.behind_by == Some(0) {
            bail!("#{number} is already up to date with {}", pull.base_ref);
        }
        github
            .update_branch(&repo.owner, &repo.name, number, &pull.head_sha)
            .await
            .map_err(|error| update_refused(pull, &error))?;
        match self
            .moved_head(&github, &repo, number, &pull.head_sha, wait)
            .await?
        {
            Some(moved) => self.store_moved_head(&repo, &moved, &fresh).await?,
            None => self.request_pull_sync(Some(repo_id)),
        }
        self.load_pull(repo_id, number)
            .await?
            .ok_or_else(|| anyhow!("pull request #{number} vanished from the cache"))
    }

    /// Why the task linked to a pull request must not have its branch moved
    /// now: an agent working on it, or a head of its own not pushed yet,
    /// which the update would push over.
    async fn update_block(&self, repo_id: Uuid, number: i64) -> Result<Option<String>> {
        let Some(issue) = IssueService::new(&self.db)
            .find_by_pull_request(repo_id, number)
            .await?
        else {
            return Ok(None);
        };
        let key = &issue.issue_key;
        if RunService::new(&self.db).live_on(issue.id).await?.is_some() {
            return Ok(Some(format!(
                "An agent is working on {key}; update the branch when its turn ends"
            )));
        }
        let jobs = RunnerJobService::new(&self.db);
        let unpushed = if jobs.open_pr_pending(issue.id).await? {
            true
        } else {
            match RunService::new(&self.db)
                .newest_succeeded(issue.id, true, None)
                .await?
            {
                Some(run) => jobs
                    .last_push(issue.id)
                    .await?
                    .is_none_or(|pushed| pushed.run_id != Some(run.to_string())),
                None => false,
            }
        };
        Ok(unpushed.then(|| {
            format!(
                "{key} has work that is not on the pull request yet; update the branch after it is pushed"
            )
        }))
    }

    /// The pull request once its head has moved from `head`, or `None` when
    /// it has not after [`HEAD_READS`] reads. Each round reads first, so a
    /// head that moved at once costs no wait.
    async fn moved_head(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        number: i64,
        head: &str,
        wait: Duration,
    ) -> Result<Option<Value>> {
        for read in 1..=HEAD_READS {
            let pull = github.pull(&repo.owner, &repo.name, number).await?;
            if pull["head"]["sha"].as_str().is_some_and(|sha| sha != head) {
                return Ok(Some(pull));
            }
            if read < HEAD_READS {
                time::sleep(wait).await;
            }
        }
        Ok(None)
    }

    /// Stores the head the update made: up to date with its base, CI
    /// starting on it when the old head had CI, and GitHub's conflict check
    /// of the new one.
    async fn store_moved_head(&self, repo: &LinkedRepo, pull: &Value, fresh: &Fresh) -> Result<()> {
        let had_ci = fresh.pull_request.ci_state != CiState::None;
        let asked = AskedNow {
            ci: had_ci.then_some(CiState::Running),
            mergeable: Some(MergeableState::from_github(&pull["mergeable"])),
            behind_by: Some(0),
        };
        let before = PullRequestService::new(&self.db)
            .find(repo.id, fresh.pull_request.number)
            .await?;
        self.store_pull(
            repo,
            pull,
            fresh.pull_request.review_state,
            asked,
            before.as_ref(),
        )
        .await
    }
}
