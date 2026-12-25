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

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context as _, Result};
use async_graphql::ID;
use chrono::{DateTime, Utc};
use hulahoop_core::IssueStatus;
use serde_json::Value;
use uuid::Uuid;

use crate::db;
use crate::engine::Engine;
use crate::github::{Github, GithubError};
use crate::services::pull_requests::{CachedPull, PendingComment, PullRecord};
use crate::services::{IssueService, PullRequestService, RunService, SettingService};
use futures::stream;
use std::sync::Arc;
use tokio::fs;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio::time;
use tokio::time::Instant;
use upkeep::AskedNow;

use cache::rate_limit_reason;
pub use cache::{GithubCache, SyncSignal};
use gate::same_repository;
pub use gate::{gate, Gate};
pub use reading::{ci_state, review, review_state, token_hint, Review};
use reading::{is_merged, non_empty, parse_time, timestamp};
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
    // ---------------------------------------------------------- the sync

    /// Asks the background sync to run now. `Some(repo)` narrows it to that
    /// repository; `None` syncs all of them.
    pub fn request_pull_sync(&self, repo_id: Option<Uuid>) {
        {
            let mut pending = match self.pull_sync.pending.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            match repo_id {
                Some(id) => pending.repos.push(id),
                None => pending.all = true,
            }
        }
        self.pull_sync.wake.notify_one();
    }

    /// The background sync: once at start, then every [`SYNC_INTERVAL`] or
    /// sooner when something asks. A failed sync is logged and tried again on
    /// the next round; per-repository problems are recorded, not raised.
    pub async fn pull_sync_loop(self: Arc<Self>) {
        let mut only: Option<Vec<Uuid>> = None;
        // A fixed deadline: an early, narrowed sync must not push the next full
        // one back, or a busy server would never sync every repository.
        let mut due = Instant::now();
        loop {
            if only.is_none() {
                due = Instant::now() + SYNC_INTERVAL;
            }
            if let Err(error) = self.sync_pull_requests(only.as_deref()).await {
                tracing::warn!("pull request sync failed: {error:#}");
            }
            only = tokio::select! {
                _ = time::sleep_until(due) => None,
                _ = self.pull_sync.wake.notified() => self.pull_sync.take(),
            };
        }
    }

    /// Brings the cache in step with GitHub for every linked repository, or the
    /// ones named. One repository GitHub refuses does not stop the others: its
    /// reason is recorded and shown, and the rest sync.
    pub async fn sync_pull_requests(&self, only: Option<&[Uuid]>) -> Result<DateTime<Utc>> {
        let synced = self.sync_linked_repos(only).await;
        // A sync may have opened conflict checks, or answered them.
        self.pull_sync.checks.notify_one();
        synced
    }

    async fn sync_linked_repos(&self, only: Option<&[Uuid]>) -> Result<DateTime<Utc>> {
        let _running = self.pull_sync.running.lock().await;
        if let Some(until) = self.github_cache.rate_limited() {
            bail!("{}", rate_limit_reason(until));
        }
        for repo in self.linked_repos().await? {
            if only.is_some_and(|only| !only.contains(&repo.id)) {
                continue;
            }
            let problem = match self.sync_repo(&repo).await {
                Ok(()) => None,
                Err(error) => {
                    tracing::warn!(repo = %repo.full_name(), "pull request sync: {error:#}");
                    if let Some(until) = GithubError::rate_limit(&error) {
                        // Every further call would be refused too: stop here,
                        // say until when, and leave the other repositories as
                        // they were.
                        self.github_cache.limit_until(until);
                        let reason = rate_limit_reason(until);
                        PullRequestService::new(&self.db)
                            .set_sync_problem(repo.id, &reason)
                            .await?;
                        bail!("{reason}");
                    }
                    Some(format!("{error:#}"))
                }
            };
            PullRequestService::new(&self.db)
                .record_sync(repo.id, problem)
                .await?;
        }
        let now = Utc::now();
        SettingService::new(&self.db)
            .set(SYNCED_AT_KEY, &now.to_rfc3339())
            .await?;
        Ok(now)
    }

    /// One repository: the hundred most recently updated pull requests and
    /// every open one. Reviews are read again when a pull request changed, CI
    /// when its head moved, while it runs, and every few minutes otherwise.
    async fn sync_repo(&self, repo: &LinkedRepo) -> Result<()> {
        let full = repo.full_name();
        let listing = format!("could not list pull requests in {full}");
        // The first listing picks the client: the person's token, or the App
        // when the token cannot see this repository.
        let (github, recent) = self
            .read_github(repo, |github| {
                let (owner, name) = (repo.owner.clone(), repo.name.clone());
                async move {
                    let recent = github.pulls_page(&owner, &name, "all", 1).await?;
                    Ok((github, recent))
                }
            })
            .await
            .context(listing.clone())?;
        let mut seen: HashMap<i64, Value> = HashMap::new();
        let open = github
            .open_pulls(&repo.owner, &repo.name)
            .await
            .context(listing)?;
        for pull in recent.into_iter().chain(open) {
            if let Some(number) = pull["number"].as_i64() {
                seen.insert(number, pull);
            }
        }

        // When a pull request last merged in this repository. A merge moves a
        // base branch, which can put any other open pull request in conflict
        // without GitHub touching that one's `updated_at`; its conflict check
        // is asked again when it is older than this.
        let last_merge = seen
            .values()
            .filter_map(|pull| parse_time(&pull["merged_at"]))
            .max();
        self.open_checks_after_seen_merge(repo, last_merge).await?;

        let cached: HashMap<i64, CachedPull> = PullRequestService::new(&self.db)
            .of_repo(repo.id)
            .await?
            .into_iter()
            .map(|row| (row.number, row))
            .collect();

        let cutoff = Utc::now() - chrono::Duration::days(KEEP_CLOSED_DAYS);
        for (number, listed) in &seen {
            let open = listed["state"].as_str() == Some("open");
            let closed_at = parse_time(&listed["closed_at"]).or(parse_time(&listed["updated_at"]));
            if !open && closed_at.is_some_and(|at| at < cutoff) {
                continue;
            }
            let before = cached.get(number);
            if let Err(error) = self
                .refresh_pull(&github, repo, listed, before, last_merge)
                .await
            {
                if GithubError::rate_limit(&error).is_some() {
                    return Err(error);
                }
                tracing::warn!(repo = %full, number, "pull request sync: {error:#}");
            }
        }

        // An open pull request that fell out of both listings closed some time
        // ago; ask for it directly so the cache does not keep it open forever.
        for (number, row) in &cached {
            if row.state != "open" || seen.contains_key(number) {
                continue;
            }
            match github.pull(&repo.owner, &repo.name, *number).await {
                Ok(pull) => {
                    if let Err(error) = self
                        .refresh_pull(&github, repo, &pull, Some(row), last_merge)
                        .await
                    {
                        tracing::warn!(repo = %full, number, "pull request sync: {error:#}");
                    }
                }
                // Only GitHub saying it is gone removes it; an outage, a
                // timeout or a rate limit keeps the row for the next round.
                Err(error) if GithubError::is_gone(&error) => {
                    PullRequestService::new(&self.db)
                        .delete(repo.id, *number)
                        .await?;
                }
                Err(error) => {
                    if GithubError::rate_limit(&error).is_some() {
                        return Err(error);
                    }
                    tracing::warn!(repo = %full, number, "pull request sync: {error:#}");
                }
            }
        }

        PullRequestService::new(&self.db)
            .prune_closed(repo.id, &cutoff.to_rfc3339())
            .await?;
        Ok(())
    }

    /// Updates one cached pull request from its listing, asking GitHub for
    /// more only where the listing says something changed. `last_merge` is when
    /// a pull request last merged in the repository, which may have moved this
    /// one's base branch.
    async fn refresh_pull(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        listed: &Value,
        before: Option<&CachedPull>,
        last_merge: Option<DateTime<Utc>>,
    ) -> Result<()> {
        let number = listed["number"].as_i64().unwrap_or_default();
        let open = listed["state"].as_str() == Some("open");
        let updated = parse_time(&listed["updated_at"]);
        let changed = before.is_none_or(|row| Some(row.updated_at) != updated);
        let recheck =
            |at: DateTime<Utc>| Utc::now() - at > chrono::Duration::minutes(CI_RECHECK_MINUTES);

        // The listing carries no conflict check, so an open pull request is
        // read on its own when that check is due: when the listing changed,
        // when the answer is unknown (GitHub computes it in the background and
        // says null until it is done), when it is old, or when another pull
        // request merged since. GitHub's merge times are whole seconds, so a
        // merge in the same second as the check counts as after it.
        let conflicts_due = open
            && !is_merged(listed)
            && (changed
                || before.is_none_or(|row| {
                    row.mergeable.is_none()
                        || row.conflict_check_since.is_some()
                        || row.mergeable_checked_at.is_none_or(|at| {
                            recheck(at)
                                || last_merge.is_some_and(|merged| {
                                    merged + chrono::Duration::seconds(1) > at
                                })
                        })
                }));

        // The listing has no line counts nor the conflict check; the pull
        // request itself has both. One read serves both, and a payload that
        // is already the pull request itself is not read again.
        let whole = listed.get("mergeable").is_some();
        let pull = if !whole && ((changed && listed["additions"].is_null()) || conflicts_due) {
            github.pull(&repo.owner, &repo.name, number).await?
        } else {
            listed.clone()
        };
        let mergeable = pull.get("mergeable").map(MergeableState::from_github);
        let behind_by = if conflicts_due {
            self.read_behind_by(github, repo, &pull).await?
        } else {
            None
        };

        let head = pull["head"]["sha"].as_str().unwrap_or_default();
        // Reviews do not always move `updated_at`, so they are read again on
        // the same clock as CI, not only when the listing says it changed.
        let stale = before.is_none_or(|row| row.ci_checked_at.is_none_or(recheck));
        let review: Review = if !open || is_merged(&pull) || pull["draft"].as_bool() == Some(true) {
            review_state(&pull, &[]).into()
        } else if changed || stale {
            let reviews = github.reviews(&repo.owner, &repo.name, number).await?;
            review(&pull, &reviews)
        } else {
            before
                .map(|row| ReviewState::parse(&row.review_state))
                .unwrap_or(ReviewState::ReviewRequested)
                .into()
        };

        let ci_due = stale
            || before.is_some_and(|row| {
                row.head_sha != head || row.ci_state == CiState::Running.as_str()
            });
        let ci = if open && ci_due && !head.is_empty() {
            let wait = self.rerun_wait(github, repo, number, head).await?;
            let runs = github.check_runs(&repo.owner, &repo.name, head).await?;
            let combined = github
                .combined_status(&repo.owner, &repo.name, head)
                .await?;
            Some(
                self.settle_rerun_wait(wait, ci_state(&runs, &combined))
                    .await?,
            )
        } else {
            None
        };
        let asked = AskedNow {
            ci,
            mergeable,
            behind_by,
        };
        self.store_pull(repo, &pull, review, asked, before).await
    }

    /// Writes one pull request into the cache. What `asked` leaves `None` was
    /// not asked this time, which keeps what was cached; a count behind the
    /// base is kept only for the same head. Only an open pull request keeps a
    /// conflict check or that count: a closed or merged one has no base to
    /// conflict with or fall behind any more.
    async fn store_pull(
        &self,
        repo: &LinkedRepo,
        pull: &Value,
        review: impl Into<Review>,
        asked: AskedNow,
        before: Option<&CachedPull>,
    ) -> Result<()> {
        let (ci, mergeable) = (asked.ci, asked.mergeable);
        let number = pull["number"]
            .as_i64()
            .ok_or_else(|| anyhow!("GitHub sent a pull request without a number"))?;
        let count = |key: &str, cached: Option<i64>| pull[key].as_i64().or(cached).unwrap_or(0);
        let review: Review = review.into();
        let changes_requested = review
            .changes_requested
            .or(before.map(|row| row.changes_requested))
            .unwrap_or(0);
        let requested: Vec<String> = pull["requested_reviewers"]
            .as_array()
            .map(|users| {
                users
                    .iter()
                    .filter_map(|user| user["login"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let now = db::now_rfc3339();
        let ci_state = ci
            .or_else(|| before.map(|row| CiState::parse(&row.ci_state)))
            .unwrap_or(CiState::None);
        let ci_checked_at = if ci.is_some() {
            Some(now.clone())
        } else {
            before.and_then(|row| row.ci_checked_at.map(|at| at.to_rfc3339()))
        };
        let conflicts_answered = matches!(
            mergeable,
            Some(MergeableState::Clean | MergeableState::Conflicting)
        );
        let open = pull["state"].as_str() == Some("open") && !is_merged(pull);
        let head = pull["head"]["sha"].as_str().unwrap_or_default();
        let behind_by = asked.behind_by_to_store(open, head, before);
        let (mergeable, mergeable_checked_at) = if !open {
            (None, None)
        } else if let Some(state) = mergeable {
            (state.as_db().map(str::to_string), Some(now.clone()))
        } else {
            (
                before.and_then(|row| row.mergeable.clone()),
                before.and_then(|row| row.mergeable_checked_at.map(|at| at.to_rfc3339())),
            )
        };
        let repo_name = repo.full_name();
        let requested = serde_json::to_string(&requested)?;
        PullRequestService::new(&self.db)
            .store(PullRecord {
                repo_id: repo.id,
                number,
                repo_name: &repo_name,
                title: pull["title"].as_str().unwrap_or_default(),
                url: pull["html_url"].as_str().unwrap_or_default(),
                state: pull["state"].as_str().unwrap_or("open"),
                draft: pull["draft"].as_bool().unwrap_or(false),
                merged: is_merged(pull),
                author_login: pull["user"]["login"].as_str().unwrap_or_default(),
                author_avatar_url: non_empty(&pull["user"]["avatar_url"]),
                head_ref: pull["head"]["ref"].as_str().unwrap_or_default(),
                head_sha: head,
                base_ref: pull["base"]["ref"].as_str().unwrap_or_default(),
                additions: count("additions", before.map(|row| row.additions)),
                deletions: count("deletions", before.map(|row| row.deletions)),
                changed_files: count("changed_files", before.map(|row| row.changed_files)),
                review_state: review.state.as_str(),
                changes_requested,
                requested_reviewers: &requested,
                ci_state: ci_state.as_str(),
                ci_checked_at,
                mergeable,
                mergeable_checked_at,
                conflicts_answered,
                behind_by,
                created_at: timestamp(&pull["created_at"]).unwrap_or_else(|| now.clone()),
                updated_at: timestamp(&pull["updated_at"]).unwrap_or_else(|| now.clone()),
                merged_at: timestamp(&pull["merged_at"]),
                closed_at: timestamp(&pull["closed_at"]),
            })
            .await
    }

    // -------------------------------------------------------- one review

    /// One pull request, read live from GitHub: its files, comments, reviews
    /// and checks, which merge methods the repository accepts, and which of
    /// the person's buttons are on. Also refreshes the cached row, so the list
    /// agrees with what the person just saw.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub async fn pull_request_detail(
        &self,
        repo_id: Uuid,
        number: i64,
    ) -> Result<Option<PullRequestDetail>> {
        let Some(repo) = self.linked_repo(repo_id).await? else {
            return Ok(None);
        };
        let login = self.token_row().await?.map(|row| row.login);
        let (fresh, files, comments) = self
            .read_github(&repo, |github| {
                let (owner, name, login) = (repo.owner.clone(), repo.name.clone(), login.clone());
                let repo = repo.clone();
                async move {
                    futures::try_join!(
                        self.fresh_pull(&github, &repo, number, login.as_deref()),
                        github.pull_files(&owner, &name, number),
                        github.review_comments(&owner, &name, number),
                    )
                }
            })
            .await?;
        let Fresh {
            pull,
            reviews,
            runs,
            combined,
            merge_methods,
            pull_request,
            gate,
        } = fresh;
        let last_merge_method = PullRequestService::new(&self.db)
            .last_merge_method(repo_id)
            .await?;

        let mut all_comments: Vec<PullRequestComment> = comments
            .iter()
            // A comment whose line is gone from the current diff (`line` is
            // null: it is outdated) would land on whatever line now carries its
            // old number, so it is left to GitHub's own conversation view.
            .filter(|comment| comment["line"].as_i64().is_some())
            .map(|comment| PullRequestComment {
                id: ID(format!(
                    "github-{}",
                    comment["id"].as_i64().unwrap_or_default()
                )),
                path: comment["path"].as_str().unwrap_or_default().to_string(),
                line: comment["line"].as_i64().unwrap_or(0),
                side: DiffSide::parse(comment["side"].as_str().unwrap_or("RIGHT")),
                body: comment["body"].as_str().unwrap_or_default().to_string(),
                author_login: comment["user"]["login"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                created_at: parse_time(&comment["created_at"]).unwrap_or_else(Utc::now),
                pending: false,
                only_in_hulahoop: false,
            })
            .collect();
        all_comments.extend(
            self.pending_comments(repo_id, number, login.as_deref())
                .await?,
        );

        let mut checks: Vec<CheckRun> = runs
            .iter()
            .map(|run| CheckRun {
                name: run["name"].as_str().unwrap_or_default().to_string(),
                status: run["status"].as_str().unwrap_or_default().to_string(),
                conclusion: non_empty(&run["conclusion"]),
                url: non_empty(&run["html_url"]),
            })
            .collect();
        // Commit statuses read as checks too: one that is pending is still
        // running, any other has settled with its state as the conclusion.
        for status in combined["statuses"].as_array().into_iter().flatten() {
            let state = status["state"].as_str().unwrap_or_default();
            checks.push(CheckRun {
                name: status["context"].as_str().unwrap_or_default().to_string(),
                status: if state == "pending" {
                    "in_progress".to_string()
                } else {
                    "completed".to_string()
                },
                conclusion: (state != "pending").then(|| state.to_string()),
                url: non_empty(&status["target_url"]),
            });
        }

        let can_delete_branch = self.branch_left(&repo, &pull).await;

        Ok(Some(PullRequestDetail {
            pull_request,
            body: non_empty(&pull["body"]),
            files: files
                .iter()
                .map(|file| PullRequestFile {
                    path: file["filename"].as_str().unwrap_or_default().to_string(),
                    previous_path: non_empty(&file["previous_filename"]),
                    status: file["status"].as_str().unwrap_or_default().to_string(),
                    additions: file["additions"].as_i64().unwrap_or_default(),
                    deletions: file["deletions"].as_i64().unwrap_or_default(),
                    patch: file["patch"].as_str().map(str::to_string),
                })
                .collect(),
            comments: all_comments,
            reviews: reviews
                .iter()
                .filter(|review| review["state"].as_str() != Some("PENDING"))
                .map(review_out)
                .collect(),
            checks,
            merge_methods,
            last_merge_method: last_merge_method.as_deref().and_then(MergeMethod::parse),
            can_review: gate.can_review,
            review_blocked_reason: gate.review_blocked_reason,
            can_approve: gate.can_approve,
            approve_blocked_reason: gate.approve_blocked_reason,
            can_merge: gate.can_merge,
            merge_blocked_reason: gate.merge_blocked_reason,
            can_delete_branch,
        }))
    }

    /// Whether a merged pull request left its branch behind for the person to
    /// delete. Only a branch of this repository qualifies (a fork's is not
    /// theirs to remove), and only with their token, which does the deleting.
    /// A failed check hides the link rather than failing the whole page.
    async fn branch_left(&self, repo: &LinkedRepo, pull: &Value) -> bool {
        if !is_merged(pull) || !same_repository(repo, pull) {
            return false;
        }
        let Some(branch) = pull["head"]["ref"].as_str().filter(|b| !b.is_empty()) else {
            return false;
        };
        let Ok(Some((github, _))) = self.personal_github().await else {
            return false;
        };
        match github.branch_exists(&repo.owner, &repo.name, branch).await {
            Ok(left) => left,
            Err(error) => {
                tracing::debug!(repo = %repo.full_name(), branch, "could not tell whether the branch is left: {error:#}");
                false
            }
        }
    }

    /// Deletes the branch of a merged pull request on GitHub, with the
    /// person's token, and returns the pull request as it now reads.
    pub async fn delete_pull_request_branch(
        &self,
        repo_id: Uuid,
        number: i64,
    ) -> Result<PullRequestDetail> {
        let repo = self
            .linked_repo(repo_id)
            .await?
            .ok_or_else(|| anyhow!("no linked GitHub repository has id {repo_id}"))?;
        let Some((github, _)) = self.personal_github().await? else {
            bail!("{NO_TOKEN_REASON}");
        };
        let pull = github.pull(&repo.owner, &repo.name, number).await?;
        if !is_merged(&pull) {
            bail!("#{number} is not merged; its branch stays until it is");
        }
        if !same_repository(&repo, &pull) {
            bail!("#{number} comes from another repository, so its branch is not yours to delete");
        }
        let branch = pull["head"]["ref"].as_str().unwrap_or_default();
        if branch.is_empty() {
            bail!("GitHub names no branch for #{number}");
        }
        if github
            .branch_exists(&repo.owner, &repo.name, branch)
            .await?
        {
            github
                .delete_branch(&repo.owner, &repo.name, branch)
                .await?;
        }
        self.pull_request_detail(repo_id, number)
            .await?
            .ok_or_else(|| anyhow!("pull request #{number} vanished"))
    }

    /// The pull request as GitHub has it right now, with what the gate needs:
    /// reviews, CI, the merge methods the repository allows and the linked
    /// task. Refreshes the cached row on the way, so the list agrees.
    async fn fresh_pull(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        number: i64,
        login: Option<&str>,
    ) -> Result<Fresh> {
        let (o, r) = (repo.owner.as_str(), repo.name.as_str());
        let pull = github.pull(o, r, number).await?;
        let head = pull["head"]["sha"].as_str().unwrap_or_default().to_string();
        let open = pull["state"].as_str() == Some("open") && !is_merged(&pull);
        let wait = if open {
            Some(self.rerun_wait(github, repo, number, &head).await?)
        } else {
            None
        };
        let (reviews, runs, combined, settings) = futures::try_join!(
            github.reviews(o, r, number),
            github.check_runs(o, r, &head),
            github.combined_status(o, r, &head),
            github.repo(o, r),
        )?;
        let review = review(&pull, &reviews);
        let ci = match wait {
            Some(wait) => {
                self.settle_rerun_wait(wait, ci_state(&runs, &combined))
                    .await?
            }
            None => ci_state(&runs, &combined),
        };
        let before = PullRequestService::new(&self.db)
            .find(repo.id, number)
            .await?;
        // The conflict check is stored too, so the list shows what the person
        // just saw; the gate reads it back from the row.
        let behind_by = if open {
            self.read_behind_by(github, repo, &pull).await?
        } else {
            None
        };
        let asked = AskedNow {
            ci: Some(ci),
            mergeable: Some(MergeableState::from_github(&pull["mergeable"])),
            behind_by,
        };
        self.store_pull(repo, &pull, review, asked, before.as_ref())
            .await?;
        let pull_request = self
            .load_pull(repo.id, number)
            .await?
            .ok_or_else(|| anyhow!("pull request #{number} vanished from the cache"))?;

        let mut merge_methods = Vec::new();
        for (key, method) in [
            ("allow_merge_commit", MergeMethod::Merge),
            ("allow_squash_merge", MergeMethod::Squash),
            ("allow_rebase_merge", MergeMethod::Rebase),
        ] {
            // A token that cannot administer the repository may not be told;
            // GitHub's default then is that every method is allowed.
            if settings[key].as_bool().unwrap_or(true) {
                merge_methods.push(method);
            }
        }
        let task = self.task_merge_block(repo.id, number).await?;
        let gate = gate(login, &pull_request, &merge_methods, task.as_deref());
        Ok(Fresh {
            pull,
            reviews,
            runs,
            combined,
            merge_methods,
            pull_request,
            gate,
        })
    }

    /// Why the task linked to a pull request is not ready for it to merge:
    /// an agent still working on it, or a task that never reached review.
    /// A task already done is fine, as is a pull request with no task.
    async fn task_merge_block(&self, repo_id: Uuid, number: i64) -> Result<Option<String>> {
        let Some(issue) = IssueService::new(&self.db)
            .find_by_pull_request(repo_id, number)
            .await?
        else {
            return Ok(None);
        };
        if RunService::new(&self.db).live_on(issue.id).await?.is_some() {
            return Ok(Some(format!(
                "An agent is still working on {}",
                issue.issue_key
            )));
        }
        Ok(match issue.status_enum() {
            IssueStatus::InReview | IssueStatus::Done => None,
            _ => Some(format!(
                "Move {} to In review before merging",
                issue.issue_key
            )),
        })
    }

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

/// One pull request read fresh from GitHub, with its gate. See
/// [`Engine::fresh_pull`].
struct Fresh {
    pull: Value,
    reviews: Vec<Value>,
    runs: Vec<Value>,
    combined: Value,
    merge_methods: Vec<MergeMethod>,
    pull_request: PullRequest,
    gate: Gate,
}

struct WatchState {
    engine: Arc<Engine>,
    first: Option<RunDiff>,
    receiver: Receiver<Uuid>,
    last_sha: String,
    done: bool,
}

/// The detail a sent review answers with when GitHub cannot be read back:
/// what was fetched just before, with the review's comments no longer pending.
fn review_sent_detail(fresh: Fresh) -> PullRequestDetail {
    let Fresh {
        pull,
        reviews,
        merge_methods,
        pull_request,
        gate,
        ..
    } = fresh;
    PullRequestDetail {
        pull_request,
        body: non_empty(&pull["body"]),
        files: Vec::new(),
        comments: Vec::new(),
        reviews: reviews
            .iter()
            .filter(|review| review["state"].as_str() != Some("PENDING"))
            .map(review_out)
            .collect(),
        checks: Vec::new(),
        merge_methods,
        last_merge_method: None,
        can_review: gate.can_review,
        review_blocked_reason: gate.review_blocked_reason,
        can_approve: gate.can_approve,
        approve_blocked_reason: gate.approve_blocked_reason,
        can_merge: gate.can_merge,
        merge_blocked_reason: gate.merge_blocked_reason,
        // A review is only sent on an open pull request.
        can_delete_branch: false,
    }
}

fn review_out(review: &Value) -> PullRequestReview {
    PullRequestReview {
        author_login: review["user"]["login"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        state: review["state"].as_str().unwrap_or_default().to_string(),
        body: non_empty(&review["body"]),
        submitted_at: parse_time(&review["submitted_at"]),
    }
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
mod branch_choice;
mod cache;
mod conflict_check;
mod description;
mod feedback;
mod gate;
mod given_text;
mod list;
mod merge_state;
mod reading;
mod rerun_wait;
mod rows;
#[cfg(test)]
pub(crate) mod tests;
mod types;
pub(crate) mod upkeep;
