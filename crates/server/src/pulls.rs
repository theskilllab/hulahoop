//! Pull requests: the person's GitHub token, the cached list, review and merge.
//!
//! The list is a cache. The desktop polls every few seconds, and asking GitHub
//! that often would spend the rate limit on nothing, so the server syncs every
//! linked repository in the background and the list reads SQLite. One pull
//! request opened for review is fetched live, because a person deciding whether
//! to merge should see what GitHub sees now.
//!
//! Reviews and merges are made as the person, with their own token, and always
//! on GitHub first: only when GitHub has accepted a review or a merge does the
//! linked task move. A refusal leaves the task exactly where it was and hands
//! GitHub's reason to the person.
//!
//! The working diff of a live run is here too, because it is what "Watch live"
//! on a pull request shows: the runner reports it while the agent works, and a
//! subscription streams it to whoever is watching.

use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_graphql::ID;
use chrono::{DateTime, Utc};
use hulahoop_core::IssueStatus;
use serde_json::Value;
use uuid::Uuid;

use crate::db;
use crate::engine::Engine;
use crate::github::Github;
use crate::services::pull_requests::PendingComment;
use crate::services::{IssueService, PullRequestService, RunService};
use futures::stream;
use std::sync::Arc;
use tokio::fs;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio::time;
use upkeep::AskedNow;

use detail::review_sent_detail;

pub use cache::{GithubCache, SyncSignal};
pub use gate::{gate, Gate};
use reading::timestamp;
pub use reading::{ci_state, review, review_state, token_hint, Review};
pub(crate) use rows::LinkedRepo;
pub use types::{
    CheckRun, CiState, DiffSide, GithubAccount, MergeMethod, MergeableState, PullRequest,
    PullRequestComment, PullRequestDetail, PullRequestFile, PullRequestFilter, PullRequestReview,
    ReviewEvent, ReviewState, RunDiff,
};

/// How often the background sync runs.
pub const SYNC_INTERVAL: Duration = Duration::from_secs(120);
/// Closed and merged pull requests stay in the list this long after they close.
const KEEP_CLOSED_DAYS: i64 = 30;
/// CI that has settled is asked again after this long; CI still running is
/// asked on every sync.
const CI_RECHECK_MINUTES: i64 = 10;
/// The `provider` of a person's GitHub token in `personal_tokens`.
const PROVIDER: &str = "github";
/// How many repositories a new token is probed in at once.
const TOKEN_PROBES_AT_ONCE: usize = 4;
/// The `meta` key holding when the last sync finished.
const SYNCED_AT_KEY: &str = "pull_requests_synced_at";

/// Why every review and merge button is off when there is no token.
pub const NO_TOKEN_REASON: &str = "Add your GitHub token in Settings → Personal";
/// GitHub refuses a review from the pull request's own author.
pub const OWN_PULL_REASON: &str = "GitHub does not let you review your own pull request";

impl Engine {
    async fn pending_comments(
        &self,
        repo_id: Uuid,
        number: i64,
        login: Option<&str>,
    ) -> Result<Vec<PullRequestComment>> {
        let rows = PullRequestService::new(&self.db)
            .pending_comments(repo_id, number)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| comment_out(row, login))
            .collect())
    }

    /// Keeps a line comment in Hulahoop until a review sends it.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_pull_request_comment(
        &self,
        repo_id: Uuid,
        number: i64,
        path: &str,
        line: i64,
        side: DiffSide,
        body: &str,
    ) -> Result<PullRequestComment> {
        if body.trim().is_empty() {
            bail!("a comment needs some text");
        }
        if path.trim().is_empty() || line < 1 {
            bail!("a comment belongs on a line of a file");
        }
        if self.linked_repo(repo_id).await?.is_none() {
            bail!("no linked GitHub repository has id {repo_id}");
        }
        let login = self.token_row().await?.map(|row| row.login);
        let row = PendingComment {
            id: Uuid::now_v7(),
            path: path.to_string(),
            line,
            side: side.as_github().to_string(),
            body: body.trim().to_string(),
            created_at: Utc::now(),
        };
        PullRequestService::new(&self.db)
            .add_comment(repo_id, number, &row, login.as_deref().unwrap_or("you"))
            .await?;
        Ok(comment_out(row, login.as_deref()))
    }

    /// Drops a comment still pending in Hulahoop. One already on GitHub is
    /// GitHub's to delete.
    pub async fn delete_pull_request_comment(&self, id: &str) -> Result<bool> {
        let Ok(id) = Uuid::parse_str(id) else {
            bail!("only a comment still pending in Hulahoop can be deleted here");
        };
        PullRequestService::new(&self.db).delete_comment(id).await
    }

    /// Submits a review on GitHub with every pending line comment. Only once
    /// GitHub accepted it are the comments dropped here and, for a request for
    /// changes, the linked task sent back to In progress with what was asked.
    pub async fn review_pull_request(
        &self,
        repo_id: Uuid,
        number: i64,
        event: ReviewEvent,
        body: Option<&str>,
    ) -> Result<PullRequestDetail> {
        let repo = self
            .linked_repo(repo_id)
            .await?
            .ok_or_else(|| anyhow!("no linked GitHub repository has id {repo_id}"))?;
        let Some((github, login)) = self.personal_github().await? else {
            bail!("{NO_TOKEN_REASON}");
        };
        let pending = PullRequestService::new(&self.db)
            .pending_comments(repo_id, number)
            .await?;
        let note = body.map(str::trim).filter(|note| !note.is_empty());
        // An approval may stand alone, as on GitHub; a change request has to
        // say what should change.
        if event == ReviewEvent::RequestChanges && note.is_none() && pending.is_empty() {
            bail!("a change request needs a note or at least one line comment");
        }
        let comments: Vec<Value> = pending
            .iter()
            .map(|comment| {
                serde_json::json!({
                    "path": comment.path,
                    "line": comment.line,
                    "side": comment.side,
                    "body": comment.body,
                })
            })
            .collect();

        // The same gate the buttons show, on what GitHub says now.
        let fresh = self
            .fresh_pull(&github, &repo, number, Some(&login))
            .await?;
        let blocked = match event {
            ReviewEvent::Approve => &fresh.gate.approve_blocked_reason,
            ReviewEvent::RequestChanges => &fresh.gate.review_blocked_reason,
        };
        if let Some(reason) = blocked {
            bail!("{reason}");
        }

        github
            .create_review(
                &repo.owner,
                &repo.name,
                number,
                event.as_github(),
                note,
                &comments,
            )
            .await?;

        // GitHub has the review. Nothing below may turn that into a failure
        // the person would retry, sending the same review twice: what goes
        // wrong here is logged and the review stands.
        if let Err(error) = self.drop_sent_comments(&pending).await {
            tracing::warn!(
                number,
                "the review was sent, but its comments stay pending here: {error:#}"
            );
        }

        if event == ReviewEvent::RequestChanges {
            if let Some(issue) = IssueService::new(&self.db)
                .find_by_pull_request(repo_id, number)
                .await?
            {
                if issue.status_enum() == IssueStatus::InReview {
                    let mut text = format!("Changes requested on pull request #{number}.");
                    if let Some(note) = note {
                        text.push_str("\n\n");
                        text.push_str(note);
                    }
                    if !pending.is_empty() {
                        text.push_str("\n\nLine comments:");
                        for comment in &pending {
                            text.push_str(&format!(
                                "\n- `{}` line {}: {}",
                                comment.path, comment.line, comment.body
                            ));
                        }
                    }
                    if let Err(error) = self.request_changes(issue.id, &text).await {
                        tracing::warn!(
                            number,
                            "the review was sent, but the task was not sent back: {error:#}"
                        );
                    }
                }
            }
        }

        match self.pull_request_detail(repo_id, number).await {
            Ok(Some(detail)) => Ok(detail),
            outcome => {
                if let Err(error) = &outcome {
                    tracing::warn!(
                        number,
                        "the review was sent, but reading it back failed: {error:#}"
                    );
                }
                Ok(review_sent_detail(fresh))
            }
        }
    }

    /// Drops the comments a review just carried to GitHub, all or none.
    async fn drop_sent_comments(&self, sent: &[PendingComment]) -> Result<()> {
        let ids: Vec<Uuid> = sent.iter().map(|comment| comment.id).collect();
        PullRequestService::new(&self.db)
            .delete_comments(&ids)
            .await
    }

    /// Merges on GitHub, then records it: the method becomes the repository's
    /// preselected one, and a linked task in review closes exactly as the
    /// task's own Merge button closes it.
    ///
    /// The gate is checked again here on what GitHub says now, and the merge
    /// is pinned to `head_sha` (the head the person reviewed; the cached one
    /// when not given), so commits pushed since are never merged unseen.
    pub async fn merge_pull_request(
        &self,
        repo_id: Uuid,
        number: i64,
        method: MergeMethod,
        head_sha: Option<&str>,
    ) -> Result<PullRequest> {
        let repo = self
            .linked_repo(repo_id)
            .await?
            .ok_or_else(|| anyhow!("no linked GitHub repository has id {repo_id}"))?;
        let Some((github, login)) = self.personal_github().await? else {
            bail!("{NO_TOKEN_REASON}");
        };
        let seen = match head_sha.map(str::trim).filter(|sha| !sha.is_empty()) {
            Some(sha) => Some(sha.to_string()),
            None => PullRequestService::new(&self.db)
                .find(repo_id, number)
                .await?
                .map(|row| row.head_sha)
                .filter(|sha| !sha.is_empty()),
        };
        let fresh = self
            .fresh_pull(&github, &repo, number, Some(&login))
            .await?;
        if let Some(reason) = &fresh.gate.merge_blocked_reason {
            bail!("{reason}");
        }
        if !fresh.merge_methods.contains(&method) {
            bail!(
                "{} does not allow {} merges",
                repo.full_name(),
                method.as_github()
            );
        }
        let sha = seen.unwrap_or_else(|| fresh.pull_request.head_sha.clone());
        if sha != fresh.pull_request.head_sha {
            bail!(
                "New commits were pushed to #{number} since you looked; review them before merging"
            );
        }
        let merged = github
            .merge(&repo.owner, &repo.name, number, method.as_github(), &sha)
            .await?;

        // GitHub merged it. From here on nothing may report a failure, or the
        // person would press Merge again on a merged pull request: what goes
        // wrong is logged, and the next sync catches the cache up.
        if let Err(error) = self
            .after_merge(&repo, &github, number, method, &merged)
            .await
        {
            tracing::warn!(repo = %repo.full_name(), number, "merged on GitHub, but recording it failed: {error:#}");
        }
        match self.load_pull(repo_id, number).await {
            Ok(Some(pull)) if pull.merged => Ok(pull),
            outcome => {
                if let Err(error) = &outcome {
                    tracing::warn!(
                        number,
                        "merged on GitHub, but reading it back failed: {error:#}"
                    );
                }
                let mut pull = fresh.pull_request;
                pull.merged = true;
                pull.state = "closed".to_string();
                pull.review_state = ReviewState::Merged;
                pull.mergeable = MergeableState::Unknown;
                pull.behind_by = None;
                pull.can_rerun_checks = false;
                pull.can_update_branch = false;
                pull.merged_at = Some(Utc::now());
                Ok(pull)
            }
        }
    }

    /// What follows a merge GitHub accepted: the preselected method, the
    /// cached row and the linked task.
    async fn after_merge(
        &self,
        repo: &LinkedRepo,
        github: &Github,
        number: i64,
        method: MergeMethod,
        merged: &Value,
    ) -> Result<()> {
        PullRequestService::new(&self.db)
            .set_last_merge_method(repo.id, method.as_github())
            .await?;

        let pull = github.pull(&repo.owner, &repo.name, number).await.ok();
        if let Some(pull) = &pull {
            let before = PullRequestService::new(&self.db)
                .find(repo.id, number)
                .await?;
            self.store_pull(
                repo,
                pull,
                review_state(pull, &[]),
                AskedNow::default(),
                before.as_ref(),
            )
            .await?;
        }

        // The merge moved a base branch, which can put any other open pull
        // request in conflict without GitHub changing its `updated_at`. Their
        // answers are dropped and read as "checking" until GitHub answers
        // again; the sync asks at once, the conflict check loop after that.
        PullRequestService::new(&self.db)
            .open_conflict_checks(repo.id, number, Utc::now())
            .await?;
        self.request_pull_sync(Some(repo.id));
        self.pull_sync.checks.notify_one();

        if let Some(issue) = IssueService::new(&self.db)
            .find_by_pull_request(repo.id, number)
            .await?
        {
            if issue.status_enum() == IssueStatus::InReview {
                let revision = merged["sha"]
                    .as_str()
                    .or_else(|| pull.as_ref().and_then(|p| p["merge_commit_sha"].as_str()))
                    .map(str::to_string);
                if let Some(revision) = revision {
                    let merged_at = pull.as_ref().and_then(|p| timestamp(&p["merged_at"]));
                    self.record_github_merge(issue.id, repo.id, &revision, merged_at)
                        .await?;
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------ the live diff

    /// Stores a working diff the runner reported for a live run and tells
    /// whoever is watching. A report for a run that already finished is
    /// dropped: its final diff has been published and nothing follows it.
    pub async fn record_live_diff(&self, run_id: Uuid, patch: &str) -> Result<()> {
        let run = RunService::new(&self.db).get(run_id).await?;
        if !run.status_enum().is_live() {
            return Ok(());
        }
        let dir = Path::new(&run.artifact_dir);
        fs::create_dir_all(dir).await?;
        fs::write(dir.join("live.diff.patch"), patch).await?;
        self.publish_diff(run_id);
        Ok(())
    }

    /// Tells every watcher of a run that its diff changed or that it ended.
    /// Only the run's id travels: each watcher reads the diff itself, so the
    /// channel holds no patches and a watcher that fell behind loses nothing.
    /// Every path that ends a run calls this. Nobody watching is fine.
    pub fn publish_diff(&self, run_id: Uuid) {
        let _ = self.diffs.send(run_id);
    }

    /// The diff a watcher starts from: the latest working diff while the run
    /// is live, the final one once it finished. A run that ended without one
    /// (cancelled, declared dead) keeps showing its last working diff.
    pub async fn current_diff(&self, run_id: Uuid) -> Result<RunDiff> {
        let run = RunService::new(&self.db).get(run_id).await?;
        let live = run.status_enum().is_live();
        let dir = Path::new(&run.artifact_dir);
        let mut file = dir.join(if live {
            "live.diff.patch"
        } else {
            "diff.patch"
        });
        if !live && !fs::try_exists(&file).await.unwrap_or(false) {
            file = dir.join("live.diff.patch");
        }
        let patch = fs::read_to_string(&file).await.unwrap_or_default();
        let updated_at = fs::metadata(&file)
            .await
            .and_then(|meta| meta.modified())
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|_| Utc::now());
        Ok(RunDiff {
            run_id,
            sha: db::sha256_hex(patch.as_bytes()),
            patch,
            live,
            updated_at,
        })
    }

    /// Every diff of one run from now on: the current one first, then each
    /// change, ending after the final one. The run's status is also read on a
    /// slow clock, so a watcher ends even if a run-ending path never said so.
    pub async fn watch_diff(
        self: &Arc<Self>,
        run_id: Uuid,
    ) -> Result<impl futures::Stream<Item = RunDiff> + Send + 'static> {
        // Subscribe before reading, so a change between the two is not lost.
        let receiver = self.diffs.subscribe();
        let current = self.current_diff(run_id).await?;
        let state = WatchState {
            engine: self.clone(),
            first: Some(current.clone()),
            receiver,
            last_sha: current.sha,
            done: false,
        };
        Ok(stream::unfold(state, move |mut state| async move {
            if state.done {
                return None;
            }
            if let Some(first) = state.first.take() {
                state.done = !first.live;
                return Some((first, state));
            }
            loop {
                let look = tokio::select! {
                    signal = state.receiver.recv() => match signal {
                        Ok(id) => id == run_id,
                        // Fell behind: what was missed is on disk.
                        Err(RecvError::Lagged(_)) => true,
                        Err(RecvError::Closed) => return None,
                    },
                    _ = time::sleep(WATCH_BACKSTOP) => true,
                };
                if !look {
                    continue;
                }
                let Ok(diff) = state.engine.current_diff(run_id).await else {
                    return None;
                };
                if diff.live && diff.sha == state.last_sha {
                    continue;
                }
                state.last_sha = diff.sha.clone();
                state.done = !diff.live;
                return Some((diff, state));
            }
        }))
    }
}

/// How often a diff watcher checks the run itself, whatever it was told.
const WATCH_BACKSTOP: Duration = Duration::from_secs(30);

struct WatchState {
    engine: Arc<Engine>,
    first: Option<RunDiff>,
    receiver: Receiver<Uuid>,
    last_sha: String,
    done: bool,
}

fn comment_out(row: PendingComment, login: Option<&str>) -> PullRequestComment {
    PullRequestComment {
        id: ID(row.id.to_string()),
        path: row.path,
        line: row.line,
        side: DiffSide::parse(&row.side),
        body: row.body,
        author_login: login.unwrap_or("you").to_string(),
        created_at: row.created_at,
        pending: true,
        only_in_hulahoop: login.is_none(),
    }
}

mod account;
mod branch;
mod branch_choice;
mod cache;
mod conflict_check;
mod description;
mod detail;
mod feedback;
mod gate;
mod given_text;
mod list;
mod merge_state;
mod reading;
mod rerun_wait;
mod rows;
mod sync;
#[cfg(test)]
pub(crate) mod tests;
mod types;
pub(crate) mod upkeep;
