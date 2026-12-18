//! The conflict check a merge leaves waiting on GitHub's answer. It lives in
//! the pull request's row, so a restart forgets nothing and the list can tell
//! "checking" from an answer it never had.

use super::rows::PullRow;
use super::{cached, into_pulls, linked, CachedPull, PullRequestService};
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::PullRequests;
use hulahoop_entity::pull_requests::Column;
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, UpdateMany};
use uuid::Uuid;

/// Drops the stored conflict answer and opens a check from `at`.
fn opening(at: DateTime<Utc>) -> UpdateMany<PullRequests> {
    PullRequests::update_many()
        .col_expr(Column::Mergeable, Expr::null())
        .col_expr(Column::MergeableCheckedAt, Expr::null())
        .col_expr(Column::ConflictCheckSince, Expr::val(at.to_rfc3339()))
        .col_expr(Column::ConflictCheckAsks, Expr::val(0))
        .filter(Column::State.eq("open"))
}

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
        opening(at)
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.ne(except))
            .exec(&self.db.orm)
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
        opening(at)
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Open pull requests of linked repositories whose conflict check is open
    /// and has been asked about fewer than `limit` extra times.
    pub async fn waiting_conflict_checks(&self, limit: i64) -> Result<Vec<CachedPull>> {
        let rows = cached()
            .filter(linked())
            .filter(Column::State.eq("open"))
            .filter(Column::ConflictCheckSince.is_not_null())
            .filter(Column::ConflictCheckAsks.lt(limit))
            .into_model::<PullRow>()
            .all(&self.db.orm)
            .await?;
        into_pulls(rows)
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
        let update = PullRequests::update_many()
            .col_expr(Column::Mergeable, Expr::val(answer.map(str::to_owned)))
            .col_expr(Column::MergeableCheckedAt, Expr::val(at.to_rfc3339()));
        let update = if answer.is_some() {
            update
                .col_expr(Column::ConflictCheckSince, Expr::null())
                .col_expr(Column::ConflictCheckAsks, Expr::val(0))
        } else {
            update.col_expr(
                Column::ConflictCheckAsks,
                Expr::col(Column::ConflictCheckAsks).add(1),
            )
        };
        update
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .filter(Column::State.eq("open"))
            .filter(Column::ConflictCheckSince.is_not_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Ends a conflict check without an answer, for a pull request that is no
    /// longer open; the next sync stores what it became.
    pub async fn close_conflict_check(&self, repo_id: Uuid, number: i64) -> Result<()> {
        PullRequests::update_many()
            .col_expr(Column::ConflictCheckSince, Expr::null())
            .col_expr(Column::ConflictCheckAsks, Expr::val(0))
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}
