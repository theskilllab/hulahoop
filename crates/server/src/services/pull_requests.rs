//! The pull requests Hulahoop has read from GitHub, kept so the screens do
//! not ask GitHub for every paint, and what is known about each repository's
//! last sync.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

mod comments;
mod conflict_checks;
mod upkeep;

pub use comments::PendingComment;

/// A cached pull request, as stored, with the task that opened it when one
/// did.
#[derive(Debug, Clone, sqlx::FromRow)]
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
const LINKED_ONLY: &str = "p.repo_id in (select id from repos where remote_url is not null)";

const SELECT: &str = "select p.*,
        (select i.id from issues i where i.repo_id = p.repo_id and i.pr_number = p.number
          order by i.created_at desc limit 1) as issue_id
   from pull_requests p";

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
        Ok(sqlx::query_as::<_, CachedPull>(AssertSqlSafe(format!(
            "{SELECT} where {LINKED_ONLY} order by p.updated_at desc"
        )))
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many cached pull requests of linked repositories are open.
    pub async fn open_count(&self) -> Result<i64> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "select count(*) from pull_requests p where p.state = 'open' and {LINKED_ONLY}"
        )))
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// One cached pull request, or `None` when it is not cached.
    pub async fn find(&self, repo_id: Uuid, number: i64) -> Result<Option<CachedPull>> {
        Ok(sqlx::query_as::<_, CachedPull>(AssertSqlSafe(format!(
            "{SELECT} where p.repo_id = ? and p.number = ?"
        )))
        .bind(repo_id)
        .bind(number)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Everything cached for one repository.
    pub async fn of_repo(&self, repo_id: Uuid) -> Result<Vec<CachedPull>> {
        Ok(
            sqlx::query_as::<_, CachedPull>(AssertSqlSafe(format!("{SELECT} where p.repo_id = ?")))
                .bind(repo_id)
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// Store what a sync read. A row already newer than this is kept: a sync
    /// that read GitHub before a merge must not write the pull request back
    /// open over the merge recorded after it. GitHub's times are whole
    /// seconds, so a merge is never undone either. An open conflict check
    /// stays open unless this read answered it or the pull request closed.
    pub async fn store(&self, pull: PullRecord<'_>) -> Result<()> {
        sqlx::query(
            "insert into pull_requests
               (repo_id, number, repo_name, title, url, state, draft, merged, author_login,
                author_avatar_url, head_ref, head_sha, base_ref, additions, deletions, changed_files,
                review_state, changes_requested, requested_reviewers, ci_state, ci_checked_at,
                mergeable, mergeable_checked_at, behind_by, created_at, updated_at, merged_at,
                closed_at, synced_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             on conflict (repo_id, number) do update set
               repo_name = excluded.repo_name, title = excluded.title, url = excluded.url,
               state = excluded.state, draft = excluded.draft, merged = excluded.merged,
               author_login = excluded.author_login, author_avatar_url = excluded.author_avatar_url,
               head_ref = excluded.head_ref, head_sha = excluded.head_sha, base_ref = excluded.base_ref,
               additions = excluded.additions, deletions = excluded.deletions,
               changed_files = excluded.changed_files, review_state = excluded.review_state,
               changes_requested = excluded.changes_requested,
               requested_reviewers = excluded.requested_reviewers, ci_state = excluded.ci_state,
               ci_checked_at = excluded.ci_checked_at, mergeable = excluded.mergeable,
               mergeable_checked_at = excluded.mergeable_checked_at,
               behind_by = excluded.behind_by, created_at = excluded.created_at,
               updated_at = excluded.updated_at, merged_at = excluded.merged_at,
               closed_at = excluded.closed_at, synced_at = excluded.synced_at,
               conflict_check_since = case when ?30 or excluded.state != 'open' or excluded.merged = 1
                 then null else pull_requests.conflict_check_since end,
               conflict_check_asks = case when ?30 or excluded.state != 'open' or excluded.merged = 1
                 then 0 else pull_requests.conflict_check_asks end
             where excluded.updated_at >= pull_requests.updated_at
               and (excluded.merged = 1 or pull_requests.merged = 0)",
        )
        .bind(pull.repo_id)
        .bind(pull.number)
        .bind(pull.repo_name)
        .bind(pull.title)
        .bind(pull.url)
        .bind(pull.state)
        .bind(pull.draft)
        .bind(pull.merged)
        .bind(pull.author_login)
        .bind(pull.author_avatar_url)
        .bind(pull.head_ref)
        .bind(pull.head_sha)
        .bind(pull.base_ref)
        .bind(pull.additions)
        .bind(pull.deletions)
        .bind(pull.changed_files)
        .bind(pull.review_state)
        .bind(pull.changes_requested)
        .bind(pull.requested_reviewers)
        .bind(pull.ci_state)
        .bind(pull.ci_checked_at)
        .bind(pull.mergeable)
        .bind(pull.mergeable_checked_at)
        .bind(pull.behind_by)
        .bind(pull.created_at)
        .bind(pull.updated_at)
        .bind(pull.merged_at)
        .bind(pull.closed_at)
        .bind(now_rfc3339())
        .bind(pull.conflicts_answered)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Drop a pull request GitHub says is gone.
    pub async fn delete(&self, repo_id: Uuid, number: i64) -> Result<()> {
        sqlx::query("delete from pull_requests where repo_id = ? and number = ?")
            .bind(repo_id)
            .bind(number)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Drop a repository's pull requests that closed before `cutoff`.
    pub async fn prune_closed(&self, repo_id: Uuid, cutoff: &str) -> Result<()> {
        sqlx::query(
            "delete from pull_requests where repo_id = ? and state = 'closed'
               and coalesce(closed_at, updated_at) < ?",
        )
        .bind(repo_id)
        .bind(cutoff)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// What the last sync could not do, as `(repository, sentence)`.
    pub async fn sync_problems(&self) -> Result<Vec<(Uuid, String)>> {
        Ok(sqlx::query_as(
            "select repo_id, sync_problem from pull_request_repos where sync_problem is not null",
        )
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Say why a repository could not be synced, leaving when it last was.
    pub async fn set_sync_problem(&self, repo_id: Uuid, problem: &str) -> Result<()> {
        sqlx::query(
            "insert into pull_request_repos (repo_id, sync_problem) values (?, ?)
             on conflict (repo_id) do update set sync_problem = excluded.sync_problem",
        )
        .bind(repo_id)
        .bind(problem)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record that a repository was just synced, with what went wrong if
    /// anything did.
    pub async fn record_sync(&self, repo_id: Uuid, problem: Option<String>) -> Result<()> {
        sqlx::query(
            "insert into pull_request_repos (repo_id, synced_at, sync_problem) values (?, ?, ?)
             on conflict (repo_id) do update set synced_at = excluded.synced_at,
               sync_problem = excluded.sync_problem",
        )
        .bind(repo_id)
        .bind(now_rfc3339())
        .bind(problem)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// How the last pull request in this repository was merged, so the next
    /// merge offers the same way first.
    pub async fn last_merge_method(&self, repo_id: Uuid) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar(
                "select last_merge_method from pull_request_repos where repo_id = ?",
            )
            .bind(repo_id)
            .fetch_optional(&self.db.pool)
            .await?
            .flatten(),
        )
    }

    pub async fn set_last_merge_method(&self, repo_id: Uuid, method: &str) -> Result<()> {
        sqlx::query(
            "insert into pull_request_repos (repo_id, last_merge_method) values (?, ?)
             on conflict (repo_id) do update set last_merge_method = excluded.last_merge_method",
        )
        .bind(repo_id)
        .bind(method)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
