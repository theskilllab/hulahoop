//! What a pull request, its review and its diff look like to the app.

use async_graphql::{ComplexObject, Context, Enum, SimpleObject, ID};
use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::gql;
use crate::model::{Issue, Run};
use crate::services::{IssueService, RunService};

/// The person's GitHub account, as their token showed it when it was checked.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct GithubAccount {
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    /// Enough of the token to recognise it, never enough to use it.
    pub token_hint: String,
    pub validated_at: DateTime<Utc>,
    /// What the token cannot do in the linked repositories; empty when it can
    /// do everything the screen needs.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum PullRequestFilter {
    Open,
    NeedsMyReview,
    Mine,
    ByAgents,
    FailingCi,
    Merged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum ReviewState {
    Draft,
    ReviewRequested,
    Approved,
    ChangesRequested,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum CiState {
    Passing,
    Failing,
    Running,
    None,
}

/// Whether an open pull request merges cleanly into its base branch, as
/// GitHub's conflict check last said. `Unknown` until GitHub has been asked,
/// and while it is still computing the answer.
///
/// `Checking` and `Unconfirmed` are never stored: they are read off an open
/// conflict check, which a merge opens on the other pull requests (see
/// `conflict_check`). `Checking` hides a stale answer until GitHub gives a new
/// one; `Unconfirmed` says it never did within the bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum MergeableState {
    Clean,
    Conflicting,
    Unknown,
    Checking,
    Unconfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum ReviewEvent {
    Approve,
    RequestChanges,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum DiffSide {
    Left,
    Right,
}

impl ReviewState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::ReviewRequested => "REVIEW_REQUESTED",
            Self::Approved => "APPROVED",
            Self::ChangesRequested => "CHANGES_REQUESTED",
            Self::Merged => "MERGED",
            Self::Closed => "CLOSED",
        }
    }

    pub(super) fn parse(text: &str) -> Self {
        match text {
            "DRAFT" => Self::Draft,
            "APPROVED" => Self::Approved,
            "CHANGES_REQUESTED" => Self::ChangesRequested,
            "MERGED" => Self::Merged,
            "CLOSED" => Self::Closed,
            _ => Self::ReviewRequested,
        }
    }
}

impl CiState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Passing => "PASSING",
            Self::Failing => "FAILING",
            Self::Running => "RUNNING",
            Self::None => "NONE",
        }
    }

    pub(super) fn parse(text: &str) -> Self {
        match text {
            "PASSING" => Self::Passing,
            "FAILING" => Self::Failing,
            "RUNNING" => Self::Running,
            _ => Self::None,
        }
    }
}

impl MergeableState {
    /// GitHub's `mergeable`: a boolean, or null while it computes.
    pub(super) fn from_github(mergeable: &Value) -> Self {
        match mergeable.as_bool() {
            Some(true) => Self::Clean,
            Some(false) => Self::Conflicting,
            None => Self::Unknown,
        }
    }

    /// The stored word; unknown is stored as null.
    pub(super) fn as_db(self) -> Option<&'static str> {
        match self {
            Self::Clean => Some("clean"),
            Self::Conflicting => Some("conflicting"),
            Self::Unknown | Self::Checking | Self::Unconfirmed => None,
        }
    }

    pub(super) fn parse(text: Option<&str>) -> Self {
        match text {
            Some("clean") => Self::Clean,
            Some("conflicting") => Self::Conflicting,
            _ => Self::Unknown,
        }
    }
}

impl MergeMethod {
    /// The word GitHub's merge endpoint takes.
    pub(super) fn as_github(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        match text {
            "merge" => Some(Self::Merge),
            "squash" => Some(Self::Squash),
            "rebase" => Some(Self::Rebase),
            _ => None,
        }
    }
}

impl ReviewEvent {
    pub(super) fn as_github(self) -> &'static str {
        match self {
            Self::Approve => "APPROVE",
            Self::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

impl DiffSide {
    pub(super) fn as_github(self) -> &'static str {
        match self {
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
        }
    }

    pub(super) fn parse(text: &str) -> Self {
        if text.eq_ignore_ascii_case("LEFT") {
            Self::Left
        } else {
            Self::Right
        }
    }
}

/// One pull request in the list, read from the cache.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PullRequest {
    /// `<repoId>#<number>`.
    pub id: ID,
    pub repo_id: Uuid,
    /// `owner/repo`.
    pub repo_name: String,
    pub number: i64,
    pub title: String,
    pub url: String,
    /// `open` or `closed`.
    pub state: String,
    pub draft: bool,
    pub merged: bool,
    pub author_login: String,
    pub author_avatar_url: Option<String>,
    /// Authored by the GitHub App, or linked to a task an agent works.
    pub by_agent: bool,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub additions: i64,
    pub deletions: i64,
    pub changed_files: i64,
    pub review_state: ReviewState,
    /// How many times a reviewer sent it back for changes; withdrawn
    /// (dismissed) requests are not counted. Its review round is one more.
    pub changes_requested: i64,
    pub review_requested_from_me: bool,
    pub ci_state: CiState,
    /// Whether it merges cleanly into `base_ref`; only open pull requests are
    /// asked, so a closed or merged one is `UNKNOWN`.
    pub mergeable: MergeableState,
    /// Commits the base branch has that this branch lacks; `None` when not
    /// known, closed or merged.
    pub behind_by: Option<i64>,
    /// Whether "Re-run failed checks" is offered: open, and CI failing.
    pub can_rerun_checks: bool,
    /// Whether "Update from the base branch" is offered: open, and behind.
    pub can_update_branch: bool,
    /// Why neither action can be pressed, when nothing about the pull
    /// request itself is the reason: the person has no token.
    pub upkeep_blocked_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub merged_at: Option<DateTime<Utc>>,
    #[graphql(skip)]
    pub issue_id: Option<Uuid>,
}

#[ComplexObject]
impl PullRequest {
    /// The task this pull request was opened for, if any.
    async fn issue(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Issue>> {
        match self.issue_id {
            Some(id) => Ok(Some(IssueService::new(&gql::engine(ctx).db).get(id).await?)),
            None => Ok(None),
        }
    }

    /// The linked task's run that is queued or running now, if any: the one
    /// "Watch live" follows.
    async fn live_run(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Run>> {
        let Some(issue_id) = self.issue_id else {
            return Ok(None);
        };
        Ok(RunService::new(&gql::engine(ctx).db)
            .live_on(issue_id)
            .await?)
    }
}

#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct PullRequestFile {
    pub path: String,
    pub previous_path: Option<String>,
    /// `added`, `removed`, `modified` or `renamed`.
    pub status: String,
    pub additions: i64,
    pub deletions: i64,
    /// Unified hunks; GitHub sends none for binary or very large files.
    pub patch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct PullRequestComment {
    pub id: ID,
    pub path: String,
    pub line: i64,
    pub side: DiffSide,
    pub body: String,
    /// `you` for a comment kept in Hulahoop while there is no token.
    pub author_login: String,
    pub created_at: DateTime<Utc>,
    /// Saved in Hulahoop and not on GitHub yet.
    pub pending: bool,
    /// Pending, with no token to send it with.
    pub only_in_hulahoop: bool,
}

#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct PullRequestReview {
    pub author_login: String,
    pub state: String,
    pub body: Option<String>,
    pub submitted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct CheckRun {
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub url: Option<String>,
}

/// One pull request opened for review, fetched live from GitHub.
#[derive(Debug, Clone, SimpleObject)]
pub struct PullRequestDetail {
    pub pull_request: PullRequest,
    pub body: Option<String>,
    pub files: Vec<PullRequestFile>,
    pub comments: Vec<PullRequestComment>,
    pub reviews: Vec<PullRequestReview>,
    pub checks: Vec<CheckRun>,
    /// The methods the repository accepts.
    pub merge_methods: Vec<MergeMethod>,
    /// The method used last in this repository, to preselect.
    pub last_merge_method: Option<MergeMethod>,
    pub can_review: bool,
    pub review_blocked_reason: Option<String>,
    /// Whether an approval may be sent; a change request follows `can_review`.
    pub can_approve: bool,
    pub approve_blocked_reason: Option<String>,
    pub can_merge: bool,
    pub merge_blocked_reason: Option<String>,
    /// The pull request is merged and its branch, in this same repository,
    /// is still on GitHub: the person can delete it from here.
    pub can_delete_branch: bool,
}

/// A run's working diff, as one message of the `runDiff` subscription.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct RunDiff {
    pub run_id: Uuid,
    pub patch: String,
    /// `sha256` of the patch, so a watcher can tell a change from a repeat.
    pub sha: String,
    /// False once the run has finished: this is its final diff and nothing
    /// more follows.
    pub live: bool,
    pub updated_at: DateTime<Utc>,
}
