//! The conflict check a merge leaves waiting on GitHub's answer. It lives in
//! the pull request's row, so a restart forgets nothing and the list can tell
//! "checking" from an answer it never had.

use super::{CachedPull, PullRequestService, LINKED_ONLY, SELECT};
use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

impl PullRequestService<'_> {
    /// Opens a conflict check on a repository's other open pull requests. A
    /// merge moved a base branch, which can put any of them in conflict
    /// without GitHub changing their `updated_at`, so their answers are
    /// dropped: until GitHub answers again they read as being checked.
    pub async fn open_conflict_checks(
        &self,
        repo_id: Uuid,
        except: i64,
        at: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "update pull_requests set mergeable = null, mergeable_checked_at = null,
                    conflict_check_since = ?, conflict_check_asks = 0
              where repo_id = ? and number != ? and state = 'open'",
        )
        .bind(at.to_rfc3339())
        .bind(repo_id)
        .bind(except)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Opens a conflict check on one open pull request, as
    /// [`Self::open_conflict_checks`] does for many.
    pub async fn open_conflict_check(
        &self,
        repo_id: Uuid,
        number: i64,
        at: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "update pull_requests set mergeable = null, mergeable_checked_at = null,
                    conflict_check_since = ?, conflict_check_asks = 0
              where repo_id = ? and number = ? and state = 'open'",
        )
        .bind(at.to_rfc3339())
        .bind(repo_id)
        .bind(number)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Open pull requests of linked repositories whose conflict check is open
    /// and has been asked about fewer than `limit` extra times.
    pub async fn waiting_conflict_checks(&self, limit: i64) -> Result<Vec<CachedPull>> {
        Ok(sqlx::query_as::<_, CachedPull>(AssertSqlSafe(format!(
            "{SELECT} where {LINKED_ONLY} and p.state = 'open'
                and p.conflict_check_since is not null and p.conflict_check_asks < ?"
        )))
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Records what an extra ask got. An answer (`clean` or `conflicting`)
    /// closes the check; `None`, GitHub still computing, counts one more ask.
    /// A row with no open check is left alone: something else answered it.
    pub async fn answer_conflict_check(
        &self,
        repo_id: Uuid,
        number: i64,
        answer: Option<&str>,
        at: DateTime<Utc>,
    ) -> Result<()> {
        let query = if answer.is_some() {
            "update pull_requests set mergeable = ?, mergeable_checked_at = ?,
                    conflict_check_since = null, conflict_check_asks = 0
              where repo_id = ? and number = ? and state = 'open'
                and conflict_check_since is not null"
        } else {
            "update pull_requests set mergeable = ?, mergeable_checked_at = ?,
                    conflict_check_asks = conflict_check_asks + 1
              where repo_id = ? and number = ? and state = 'open'
                and conflict_check_since is not null"
        };
        sqlx::query(query)
            .bind(answer)
            .bind(at.to_rfc3339())
            .bind(repo_id)
            .bind(number)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Ends a conflict check without an answer, for a pull request that is no
    /// longer open; the next sync stores what it became.
    pub async fn close_conflict_check(&self, repo_id: Uuid, number: i64) -> Result<()> {
        sqlx::query(
            "update pull_requests set conflict_check_since = null, conflict_check_asks = 0
              where repo_id = ? and number = ?",
        )
        .bind(repo_id)
        .bind(number)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}
