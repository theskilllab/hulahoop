//! The pull requests Hulahoop has read from GitHub, kept so the screens do
//! not ask GitHub for every paint, and what is known about each repository's
//! last sync.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{Issues, PullRequestRepos, PullRequests, Repos};
use hulahoop_entity::pull_requests::{ActiveModel, Column};
use hulahoop_entity::{issues, pull_request_repos as repo_sync, repos};
use rows::PullRow;
use sea_orm::sea_query::{
    Alias, Asterisk, Expr, ExprTrait, Func, OnConflict, Order, Query, SimpleExpr,
};
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Select};
use uuid::Uuid;

mod comments;
mod conflict_checks;
mod reruns;
mod rows;
mod upkeep;

pub use comments::PendingComment;
pub use reruns::RememberedRerun;

/// A cached pull request, as stored, with the task that opened it when one
/// did.
#[derive(Debug, Clone)]
pub struct CachedPull {
    pub repo_id: Uuid,
    pub number: i64,
    pub repo_name: String,
    pub title: String,
    pub url: String,
    pub state: String,
    pub draft: bool,
    pub merged: bool,
    pub author_login: String,
    pub author_avatar_url: Option<String>,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub additions: i64,
    pub deletions: i64,
    pub changed_files: i64,
    pub review_state: String,
    pub changes_requested: i64,
    pub requested_reviewers: String,
    pub ci_state: String,
    pub ci_checked_at: Option<DateTime<Utc>>,
    pub mergeable: Option<String>,
    pub mergeable_checked_at: Option<DateTime<Utc>>,
    /// When the conflict answer was dropped as stale and GitHub was asked
    /// again; `None` when no check is waited on.
    pub conflict_check_since: Option<DateTime<Utc>>,
    /// Extra reads of the open check that GitHub answered "still computing".
    pub conflict_check_asks: i64,
    /// Commits the base branch has that this branch lacks; `None` when not
    /// known, closed or merged.
    pub behind_by: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub merged_at: Option<DateTime<Utc>>,
    pub issue_id: Option<Uuid>,
}

/// What a sync read about one pull request, to store. Times are the text
/// GitHub sent, already checked.
pub struct PullRecord<'a> {
    pub repo_id: Uuid,
    pub number: i64,
    pub repo_name: &'a str,
    pub title: &'a str,
    pub url: &'a str,
    pub state: &'a str,
    pub draft: bool,
    pub merged: bool,
    pub author_login: &'a str,
    pub author_avatar_url: Option<String>,
    pub head_ref: &'a str,
    pub head_sha: &'a str,
    pub base_ref: &'a str,
    pub additions: i64,
    pub deletions: i64,
    pub changed_files: i64,
    pub review_state: &'a str,
    pub changes_requested: i64,
    pub requested_reviewers: &'a str,
    pub ci_state: &'a str,
    pub ci_checked_at: Option<String>,
    pub mergeable: Option<String>,
    pub mergeable_checked_at: Option<String>,
    /// GitHub answered the conflict check in this read, which ends a check
    /// that was waiting on it. False when the answer was carried over or
    /// GitHub is still computing it.
    pub conflicts_answered: bool,
    pub behind_by: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
}

/// Pull requests of repositories still linked to GitHub; an unlinked one's
/// rows wait for the next sync's clean-up, or the repository's deletion.
fn linked() -> SimpleExpr {
    let linked_repos = Query::select()
        .column((Repos, repos::Column::Id))
        .from(Repos)
        .and_where(Expr::col((Repos, repos::Column::RemoteUrl)).is_not_null())
        .to_owned();
    Expr::col((PullRequests, Column::RepoId)).in_subquery(linked_repos)
}

/// Every cached column with the newest task that opened the pull request,
/// read with `.into_model::<PullRow>()`.
fn cached() -> Select<PullRequests> {
    let task = Alias::new("i");
    let opened_by = Query::select()
        .column((task.clone(), issues::Column::Id))
        .from_as(Issues, task.clone())
        .and_where(
            Expr::col((task.clone(), issues::Column::RepoId))
                .equals((PullRequests, Column::RepoId)),
        )
        .and_where(
            Expr::col((task.clone(), issues::Column::PrNumber))
                .equals((PullRequests, Column::Number)),
        )
        .order_by((task, issues::Column::CreatedAt), Order::Desc)
        .limit(1)
        .to_owned();
    PullRequests::find().expr_as(SimpleExpr::from(opened_by), "issue_id")
}

/// Reads the rows `cached()` selects into what the service hands out.
fn into_pulls(rows: Vec<PullRow>) -> Result<Vec<CachedPull>> {
    rows.into_iter().map(CachedPull::try_from).collect()
}

/// Every read and write of the pull request cache. It holds the database;
/// what it returns is plain data.
pub struct PullRequestService<'a> {
    db: &'a Db,
}

impl<'a> PullRequestService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Every cached pull request of a linked repository, most recently
    /// updated first.
    pub async fn linked(&self) -> Result<Vec<CachedPull>> {
        let rows = cached()
            .filter(linked())
            .order_by_desc(Column::UpdatedAt)
            .into_model::<PullRow>()
            .all(&self.db.orm)
            .await?;
        into_pulls(rows)
    }

    /// How many cached pull requests of linked repositories are open.
    pub async fn open_count(&self) -> Result<i64> {
        let count = PullRequests::find()
            .select_only()
            .expr(Expr::col(Asterisk).count())
            .filter(Column::State.eq("open"))
            .filter(linked())
            .into_tuple::<i64>()
            .one(&self.db.orm)
            .await?;
        Ok(count.unwrap_or(0))
    }

    /// One cached pull request, or `None` when it is not cached.
    pub async fn find(&self, repo_id: Uuid, number: i64) -> Result<Option<CachedPull>> {
        cached()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .into_model::<PullRow>()
            .one(&self.db.orm)
            .await?
            .map(CachedPull::try_from)
            .transpose()
    }

    /// Everything cached for one repository.
    pub async fn of_repo(&self, repo_id: Uuid) -> Result<Vec<CachedPull>> {
        let rows = cached()
            .filter(Column::RepoId.eq(repo_id))
            .into_model::<PullRow>()
            .all(&self.db.orm)
            .await?;
        into_pulls(rows)
    }

    /// Store what a sync read. A row already newer than this is kept: a sync
    /// that read GitHub before a merge must not write the pull request back
    /// open over the merge recorded after it. GitHub's times are whole
    /// seconds, so a merge is never undone either. An open conflict check
    /// stays open unless this read answered it or the pull request closed.
    pub async fn store(&self, pull: PullRecord<'_>) -> Result<()> {
        let upsert = stored_over(pull.conflicts_answered);
        PullRequests::insert(record_row(pull))
            .on_conflict(upsert)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Drop a pull request GitHub says is gone.
    pub async fn delete(&self, repo_id: Uuid, number: i64) -> Result<()> {
        PullRequests::delete_many()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Drop a repository's pull requests that closed before `cutoff`.
    pub async fn prune_closed(&self, repo_id: Uuid, cutoff: &str) -> Result<()> {
        let closed_at = Func::coalesce([
            Expr::col((PullRequests, Column::ClosedAt)),
            Expr::col((PullRequests, Column::UpdatedAt)),
        ]);
        PullRequests::delete_many()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::State.eq("closed"))
            .filter(Expr::expr(closed_at).lt(cutoff))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// What the last sync could not do, as `(repository, sentence)`.
    pub async fn sync_problems(&self) -> Result<Vec<(Uuid, String)>> {
        Ok(PullRequestRepos::find()
            .select_only()
            .column(repo_sync::Column::RepoId)
            .column(repo_sync::Column::SyncProblem)
            .filter(repo_sync::Column::SyncProblem.is_not_null())
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// Say why a repository could not be synced, leaving when it last was.
    pub async fn set_sync_problem(&self, repo_id: Uuid, problem: &str) -> Result<()> {
        let row = repo_sync::ActiveModel {
            repo_id: Set(repo_id),
            sync_problem: Set(Some(problem.to_owned())),
            ..Default::default()
        };
        PullRequestRepos::insert(row)
            .on_conflict(
                OnConflict::column(repo_sync::Column::RepoId)
                    .update_column(repo_sync::Column::SyncProblem)
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record that a repository was just synced, with what went wrong if
    /// anything did.
    pub async fn record_sync(&self, repo_id: Uuid, problem: Option<String>) -> Result<()> {
        let row = repo_sync::ActiveModel {
            repo_id: Set(repo_id),
            synced_at: Set(Some(now_rfc3339())),
            sync_problem: Set(problem),
            ..Default::default()
        };
        PullRequestRepos::insert(row)
            .on_conflict(
                OnConflict::column(repo_sync::Column::RepoId)
                    .update_columns([repo_sync::Column::SyncedAt, repo_sync::Column::SyncProblem])
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// How the last pull request in this repository was merged, so the next
    /// merge offers the same way first.
    pub async fn last_merge_method(&self, repo_id: Uuid) -> Result<Option<String>> {
        let method: Option<Option<String>> = PullRequestRepos::find_by_id(repo_id)
            .select_only()
            .column(repo_sync::Column::LastMergeMethod)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(method.flatten())
    }

    pub async fn set_last_merge_method(&self, repo_id: Uuid, method: &str) -> Result<()> {
        let row = repo_sync::ActiveModel {
            repo_id: Set(repo_id),
            last_merge_method: Set(Some(method.to_owned())),
            ..Default::default()
        };
        PullRequestRepos::insert(row)
            .on_conflict(
                OnConflict::column(repo_sync::Column::RepoId)
                    .update_column(repo_sync::Column::LastMergeMethod)
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// The row a sync writes. The conflict check's two columns are left to the
/// table's defaults on insert and to `stored_over` on update.
fn record_row(pull: PullRecord<'_>) -> ActiveModel {
    ActiveModel {
        repo_id: Set(pull.repo_id),
        number: Set(pull.number),
        repo_name: Set(pull.repo_name.to_owned()),
        title: Set(pull.title.to_owned()),
        url: Set(pull.url.to_owned()),
        state: Set(pull.state.to_owned()),
        draft: Set(i64::from(pull.draft)),
        merged: Set(i64::from(pull.merged)),
        author_login: Set(pull.author_login.to_owned()),
        author_avatar_url: Set(pull.author_avatar_url),
        head_ref: Set(pull.head_ref.to_owned()),
        head_sha: Set(pull.head_sha.to_owned()),
        base_ref: Set(pull.base_ref.to_owned()),
        additions: Set(pull.additions),
        deletions: Set(pull.deletions),
        changed_files: Set(pull.changed_files),
        review_state: Set(pull.review_state.to_owned()),
        changes_requested: Set(pull.changes_requested),
        requested_reviewers: Set(pull.requested_reviewers.to_owned()),
        ci_state: Set(pull.ci_state.to_owned()),
        ci_checked_at: Set(pull.ci_checked_at),
        mergeable: Set(pull.mergeable),
        mergeable_checked_at: Set(pull.mergeable_checked_at),
        behind_by: Set(pull.behind_by),
        created_at: Set(pull.created_at),
        updated_at: Set(pull.updated_at),
        merged_at: Set(pull.merged_at),
        closed_at: Set(pull.closed_at),
        synced_at: Set(now_rfc3339()),
        conflict_check_since: NotSet,
        conflict_check_asks: NotSet,
    }
}

/// How a sync's row replaces a stored one: only when it is not older and does
/// not undo a merge, and closing the conflict check when this read answered
/// it or the pull request is no longer open.
fn stored_over(conflicts_answered: bool) -> OnConflict {
    let excluded = Alias::new("excluded");
    let new = |column: Column| Expr::col((excluded.clone(), column));
    let old = |column: Column| Expr::col((PullRequests, column));
    let check_ends = Expr::val(conflicts_answered)
        .or(new(Column::State).ne("open"))
        .or(new(Column::Merged).eq(1));
    let since =
        Expr::case(check_ends.clone(), Expr::null()).finally(old(Column::ConflictCheckSince));
    let asks = Expr::case(check_ends, 0).finally(old(Column::ConflictCheckAsks));
    let newer = new(Column::UpdatedAt)
        .gte(old(Column::UpdatedAt))
        .and(new(Column::Merged).eq(1).or(old(Column::Merged).eq(0)));
    OnConflict::columns([Column::RepoId, Column::Number])
        .update_columns([
            Column::RepoName,
            Column::Title,
            Column::Url,
            Column::State,
            Column::Draft,
            Column::Merged,
            Column::AuthorLogin,
            Column::AuthorAvatarUrl,
            Column::HeadRef,
            Column::HeadSha,
            Column::BaseRef,
            Column::Additions,
            Column::Deletions,
            Column::ChangedFiles,
            Column::ReviewState,
            Column::ChangesRequested,
            Column::RequestedReviewers,
            Column::CiState,
            Column::CiCheckedAt,
            Column::Mergeable,
            Column::MergeableCheckedAt,
            Column::BehindBy,
            Column::CreatedAt,
            Column::UpdatedAt,
            Column::MergedAt,
            Column::ClosedAt,
            Column::SyncedAt,
        ])
        .value(Column::ConflictCheckSince, since)
        .value(Column::ConflictCheckAsks, asks)
        .action_and_where(newer)
        .to_owned()
}

#[cfg(test)]
mod tests;
