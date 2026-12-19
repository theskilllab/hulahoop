//! A task's merge record: the finish that writes it together with the status,
//! and the repair of tasks left Done without one.

use super::fields::{finished, update};
use super::IssueService;
use crate::db::now_rfc3339;
use anyhow::Result;
use hulahoop_entity::issues::Column;
use hulahoop_entity::prelude::Issues;
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

/// A Done task with a pull request and no merge recorded, for the repair.
#[derive(Debug)]
pub struct MissedMerge {
    pub id: Uuid,
    pub issue_key: String,
    pub repo_id: Uuid,
    pub pr_number: i64,
}

impl IssueService<'_> {
    /// Move a task to Done and record its merge in the same write, so a task
    /// is never Done without its merge, nor recorded and left where it was.
    /// `None` keeps a revision already recorded (a landing writes its own).
    /// Returns whether the task changed; a finished task is left alone.
    pub async fn finish(&self, id: Uuid, revision: Option<&str>, merged_at: &str) -> Result<bool> {
        let kept_revision = Func::coalesce([
            Expr::val(revision.map(str::to_owned)),
            Expr::col(Column::MergeRevision),
        ]);
        let finished_now = update(id)
            .col_expr(Column::Status, Expr::val("done"))
            .col_expr(Column::StatusBeforeBlocked, Expr::val(None::<String>))
            .col_expr(Column::MergeRevision, kept_revision.into())
            .col_expr(Column::MergedAt, Expr::val(merged_at))
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .filter(Column::Status.is_not_in(finished()))
            .exec(&self.db.orm)
            .await?;
        Ok(finished_now.rows_affected > 0)
    }

    /// Done tasks with a pull request, no merge recorded and no answer from
    /// GitHub about it yet.
    pub async fn missed_merges(&self) -> Result<Vec<MissedMerge>> {
        let rows: Vec<(Uuid, String, Uuid, i64)> = Issues::find()
            .select_only()
            .columns([
                Column::Id,
                Column::IssueKey,
                Column::RepoId,
                Column::PrNumber,
            ])
            .filter(Column::Status.eq("done"))
            .filter(Column::PrNumber.is_not_null())
            .filter(Column::RepoId.is_not_null())
            .filter(Column::MergedAt.is_null())
            .filter(Column::MergeCheckedAt.is_null())
            .order_by_asc(Column::CreatedAt)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, issue_key, repo_id, pr_number)| MissedMerge {
                id,
                issue_key,
                repo_id,
                pr_number,
            })
            .collect())
    }

    /// Record a merge found after the task was already Done. `updated_at`
    /// stays, so an old task does not jump up the lists.
    pub async fn record_missed_merge(
        &self,
        id: Uuid,
        revision: &str,
        merged_at: &str,
    ) -> Result<()> {
        update(id)
            .col_expr(Column::MergeRevision, Expr::val(revision))
            .col_expr(Column::MergedAt, Expr::val(merged_at))
            .col_expr(Column::MergeCheckedAt, Expr::val(now_rfc3339()))
            .filter(Column::MergedAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Note that GitHub answered for this task and found no merge, so the
    /// repair does not ask again.
    pub async fn mark_merge_checked(&self, id: Uuid) -> Result<()> {
        update(id)
            .col_expr(Column::MergeCheckedAt, Expr::val(now_rfc3339()))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}
