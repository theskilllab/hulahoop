//! The conflict check a merge leaves waiting: while GitHub works out whether
//! the other open pull requests now conflict, they read as "checking", hold
//! Approve and Merge, and are asked again a bounded number of times instead of
//! waiting for the next sync.
//!
//! GitHub computes `mergeable` in the background and says `null` meanwhile;
//! nothing tells us when it is done, so the only way to learn sooner is to ask.

use super::{LinkedRepo, MergeableState};
use crate::engine::Engine;
use crate::github::GithubError;
use crate::services::pull_requests::CachedPull;
use crate::services::PullRequestService;
use anyhow::Result;
use chrono::{DateTime, Duration as Span, Utc};
use serde_json::Value;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time;

/// How long to wait before each extra ask, the first counted from when the
/// check opened and each later one from the ask before it.
const ASK_AGAIN_AFTER: [i64; 5] = [3, 5, 10, 20, 30];

/// Extra asks one opened check gets before it reads as unconfirmed.
const MAX_ASKS: i64 = ASK_AGAIN_AFTER.len() as i64;

/// A check open this long reads as unconfirmed whether or not it could be
/// asked: a rate limit or a stopped server must not hold the buttons forever.
const GIVE_UP_AFTER_SECS: i64 = 90;

/// The loop never asks more often than this, so a row it cannot settle (its
/// repository was unlinked meanwhile) does not spin it.
const LEAST_WAIT: Duration = Duration::from_secs(1);

/// The sentence a person reads while Approve and Merge wait on the check.
pub(crate) fn checking_reason(base_ref: &str) -> String {
    format!("Checking for conflicts with {base_ref}…")
}

/// The conflict answer to show for a row: the stored one when no check is
/// open, else `Checking` until the check runs out of asks or time.
pub(crate) fn shown(
    stored: MergeableState,
    since: Option<DateTime<Utc>>,
    asks: i64,
    now: DateTime<Utc>,
) -> MergeableState {
    match since {
        None => stored,
        Some(since) if asks >= MAX_ASKS || gave_up(since, now) => MergeableState::Unconfirmed,
        Some(_) => MergeableState::Checking,
    }
}

fn gave_up(since: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now - since >= Span::seconds(GIVE_UP_AFTER_SECS)
}

/// When the next extra ask of a waiting row is due: its delay after the later
/// of the check opening and the last read. A read from before the merge does
/// not count.
pub(crate) fn ask_due(row: &CachedPull) -> DateTime<Utc> {
    let since = row.conflict_check_since.unwrap_or(row.updated_at);
    let from = row.mergeable_checked_at.map_or(since, |at| at.max(since));
    let step = usize::try_from(row.conflict_check_asks)
        .unwrap_or(0)
        .min(ASK_AGAIN_AFTER.len() - 1);
    from + Span::seconds(ASK_AGAIN_AFTER[step])
}

/// What one extra ask found.
enum Asked {
    Answered,
    /// The pull request closed or merged meanwhile: the sync stores that.
    Gone,
    RateLimited(DateTime<Utc>),
}

impl Engine {
    /// Asks GitHub again about every waiting check that is due at `now`, and
    /// returns how many it asked. Nothing is asked while a rate limit holds.
    pub(crate) async fn ask_waiting_conflict_checks(&self, now: DateTime<Utc>) -> Result<usize> {
        let _running = self.pull_sync.running.lock().await;
        if self.github_cache.rate_limited().is_some() {
            return Ok(0);
        }
        let due: Vec<CachedPull> = self
            .live_conflict_checks(now)
            .await?
            .into_iter()
            .filter(|row| ask_due(row) <= now)
            .collect();
        let mut repos: HashMap<_, Option<LinkedRepo>> = HashMap::new();
        let mut asked = 0;
        for row in due {
            if let Entry::Vacant(slot) = repos.entry(row.repo_id) {
                slot.insert(self.linked_repo(row.repo_id).await?);
            }
            let Some(Some(repo)) = repos.get(&row.repo_id) else {
                continue;
            };
            asked += 1;
            match self.ask_conflict_check(repo, row.number, now).await? {
                Asked::Answered => {}
                Asked::Gone => self.request_pull_sync(Some(repo.id)),
                Asked::RateLimited(until) => {
                    self.github_cache.limit_until(until);
                    break;
                }
            }
        }
        Ok(asked)
    }

    /// Open checks still within their bound, whether due yet or not.
    async fn live_conflict_checks(&self, now: DateTime<Utc>) -> Result<Vec<CachedPull>> {
        Ok(PullRequestService::new(&self.db)
            .waiting_conflict_checks(MAX_ASKS)
            .await?
            .into_iter()
            .filter(|row| row.conflict_check_since.is_some_and(|at| !gave_up(at, now)))
            .collect())
    }

    /// Reads one pull request and writes only its conflict answer: storing
    /// the whole row without reading CI would hide a moved head from the sync.
    async fn ask_conflict_check(
        &self,
        repo: &LinkedRepo,
        number: i64,
        now: DateTime<Utc>,
    ) -> Result<Asked> {
        let pulls = PullRequestService::new(&self.db);
        let read = self
            .read_github(repo, |github| {
                let (owner, name) = (repo.owner.clone(), repo.name.clone());
                async move { github.pull(&owner, &name, number).await }
            })
            .await;
        let pull: Value = match read {
            Ok(pull) => pull,
            Err(error) => {
                if let Some(until) = GithubError::rate_limit(&error) {
                    return Ok(Asked::RateLimited(until));
                }
                tracing::warn!(repo = %repo.full_name(), number, "conflict check: {error:#}");
                pulls
                    .answer_conflict_check(repo.id, number, None, now)
                    .await?;
                return Ok(Asked::Answered);
            }
        };
        if pull["state"].as_str() != Some("open") || pull["merged"].as_bool() == Some(true) {
            pulls.close_conflict_check(repo.id, number).await?;
            return Ok(Asked::Gone);
        }
        let answer = MergeableState::from_github(&pull["mergeable"]).as_db();
        pulls
            .answer_conflict_check(repo.id, number, answer, now)
            .await?;
        Ok(Asked::Answered)
    }

    /// Asks the waiting checks again as each falls due, and sleeps until a
    /// merge or a sync wakes it when none is waiting.
    pub async fn conflict_check_loop(self: Arc<Self>) {
        loop {
            match self.next_conflict_ask().await {
                Ok(None) => self.pull_sync.checks.notified().await,
                Ok(Some(due)) => {
                    let wait = (due - Utc::now()).to_std().unwrap_or_default();
                    tokio::select! {
                        () = time::sleep(wait.max(LEAST_WAIT)) => {}
                        () = self.pull_sync.checks.notified() => {}
                    }
                }
                Err(error) => {
                    tracing::warn!("conflict checks: {error:#}");
                    time::sleep(LEAST_WAIT).await;
                }
            }
            if let Err(error) = self.ask_waiting_conflict_checks(Utc::now()).await {
                tracing::warn!("conflict checks: {error:#}");
            }
        }
    }

    /// When the earliest waiting check is due, or when a rate limit lifts if
    /// that is later; `None` when no check is waiting.
    async fn next_conflict_ask(&self) -> Result<Option<DateTime<Utc>>> {
        let now = Utc::now();
        let earliest = self
            .live_conflict_checks(now)
            .await?
            .iter()
            .map(ask_due)
            .min();
        let limited = self.github_cache.rate_limited();
        Ok(earliest.map(|due| limited.map_or(due, |until| until.max(due))))
    }

    /// Opens a check on each open row the sync finds a merge has moved the
    /// base under, by the rule the sync uses to read the answer again: the
    /// answer is not later than a second after the merge. A row already
    /// waiting on a check keeps it.
    pub(super) async fn open_checks_after_seen_merge(
        &self,
        repo: &LinkedRepo,
        last_merge: Option<DateTime<Utc>>,
    ) -> Result<()> {
        let Some(merged) = last_merge else {
            return Ok(());
        };
        let pulls = PullRequestService::new(&self.db);
        let now = Utc::now();
        for row in pulls.of_repo(repo.id).await? {
            let moved = row
                .mergeable_checked_at
                .is_none_or(|at| merged + Span::seconds(1) > at);
            if row.state == "open" && !row.merged && row.conflict_check_since.is_none() && moved {
                pulls.open_conflict_check(repo.id, row.number, now).await?;
            }
        }
        Ok(())
    }
}
