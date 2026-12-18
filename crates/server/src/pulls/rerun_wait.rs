//! The wait after an accepted re-run. GitHub's check list holds only the
//! latest check per job: once a re-run is asked for, the failed check leaves
//! the list a few seconds before the queued one arrives, and a reading in
//! that gap shows only successes. So while a re-run asked from the app has
//! not shown on GitHub, a reading with nothing wrong in it is stored as
//! running, and the merge gate refuses as it does for any running CI.
//!
//! The workflow runs are read before the checks: a run seen finished then
//! has its final check in the list read after it.

use super::{CiState, LinkedRepo};
use crate::engine::Engine;
use crate::github::{Github, GithubError, WorkflowRun};
use crate::services::pull_requests::RememberedRerun;
use crate::services::PullRequestService;
use anyhow::Result;
use chrono::{DateTime, TimeDelta, Utc};
use uuid::Uuid;

/// How long a remembered re-run holds at most, from the press. A clock and
/// not a count of reads: opening the pull request is a read too.
const RERUN_WAIT: TimeDelta = TimeDelta::seconds(120);

/// What GitHub shows of a remembered re-run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Seen {
    /// The run reads as it did when it failed, or could not be read.
    NotShown,
    /// The run is queued or in progress again.
    Started,
    /// The run completed on a later attempt than the one that failed.
    Finished,
}

/// What a read of the run means for the re-run asked on `remembered_attempt`;
/// `None` is a run that could not be read.
pub(super) fn seen(remembered_attempt: i64, run: Option<&WorkflowRun>) -> Seen {
    match run {
        Some(run) if !run.completed => Seen::Started,
        Some(run) if run.attempt > remembered_attempt => Seen::Finished,
        _ => Seen::NotShown,
    }
}

/// Whether a remembered re-run is still waited on after `reading`. A started
/// run whose reading shows nothing running or red is the gap itself: its new
/// check is not listed yet.
pub(super) fn stays(
    seen: Seen,
    reading: CiState,
    asked_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> bool {
    if asked_at + RERUN_WAIT <= now {
        return false;
    }
    match seen {
        Seen::NotShown => true,
        Seen::Started => matches!(reading, CiState::Passing | CiState::None),
        Seen::Finished => false,
    }
}

/// The remembered re-runs of one pull request's head, as GitHub shows them
/// now.
pub(super) struct RerunWait {
    repo_id: Uuid,
    number: i64,
    runs: Vec<(RememberedRerun, Seen)>,
}

impl Engine {
    /// Reads the re-runs remembered for `number` on `head`, forgetting those
    /// of another head, and asks GitHub about each. Nothing remembered costs
    /// no request.
    pub(super) async fn rerun_wait(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        number: i64,
        head: &str,
    ) -> Result<RerunWait> {
        let pulls = PullRequestService::new(&self.db);
        let mut remembered = pulls.reruns_of(repo.id, number).await?;
        if remembered.iter().any(|row| row.head_sha != head) {
            pulls
                .forget_reruns_of_other_heads(repo.id, number, head)
                .await?;
            remembered.retain(|row| row.head_sha == head);
        }
        let mut runs = Vec::with_capacity(remembered.len());
        for row in remembered {
            let run = read_run(github, repo, row.run_id).await?;
            let shown = seen(row.attempt, run.as_ref());
            runs.push((row, shown));
        }
        Ok(RerunWait {
            repo_id: repo.id,
            number,
            runs,
        })
    }

    /// Forgets the re-runs that are over after `reading` and answers the state
    /// to store: `reading`, held at running while a re-run is still waited
    /// on and the reading shows nothing wrong.
    pub(super) async fn settle_rerun_wait(
        &self,
        wait: RerunWait,
        reading: CiState,
    ) -> Result<CiState> {
        if wait.runs.is_empty() {
            return Ok(reading);
        }
        let now = Utc::now();
        let (kept, over): (Vec<_>, Vec<_>) = wait
            .runs
            .iter()
            .partition(|(row, seen)| stays(*seen, reading, row.asked_at, now));
        let over: Vec<i64> = over.iter().map(|(row, _)| row.run_id).collect();
        PullRequestService::new(&self.db)
            .forget_reruns(wait.repo_id, wait.number, &over)
            .await?;
        let held = !kept.is_empty() && matches!(reading, CiState::Passing | CiState::None);
        Ok(if held { CiState::Running } else { reading })
    }
}

/// One workflow run, or `None` when GitHub would not say: the sync can read
/// as the App, which may not be allowed to read Actions. A rate limit stops
/// the caller, as every other read does.
async fn read_run(github: &Github, repo: &LinkedRepo, run_id: i64) -> Result<Option<WorkflowRun>> {
    match github.workflow_run(&repo.owner, &repo.name, run_id).await {
        Ok(run) => Ok(Some(run)),
        Err(error) if GithubError::rate_limit(&error).is_some() => Err(error),
        Err(error) => {
            tracing::warn!(repo = %repo.full_name(), run_id, "could not read a re-run workflow run: {error:#}");
            Ok(None)
        }
    }
}
