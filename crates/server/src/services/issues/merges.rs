//! A task's merge record: the finish that writes it together with the status,
//! and the repair of tasks left Done without one.

use super::IssueService;
use crate::db::now_rfc3339;
use anyhow::Result;
use uuid::Uuid;

/// A Done task with a pull request and no merge recorded, for the repair.
#[derive(Debug, sqlx::FromRow)]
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
        let changed = sqlx::query(
            "update issues set status = 'done', status_before_blocked = null,
                    merge_revision = coalesce(?, merge_revision), merged_at = ?, updated_at = ?
              where id = ? and status not in ('done', 'cancelled')",
        )
        .bind(revision)
        .bind(merged_at)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?
        .rows_affected();
        Ok(changed > 0)
    }

    /// Done tasks with a pull request, no merge recorded and no answer from
    /// GitHub about it yet.
    pub async fn missed_merges(&self) -> Result<Vec<MissedMerge>> {
        Ok(sqlx::query_as(
            "select id, issue_key, repo_id, pr_number from issues
              where status = 'done' and pr_number is not null and repo_id is not null
                and merged_at is null and merge_checked_at is null
              order by created_at",
        )
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Record a merge found after the task was already Done. `updated_at`
    /// stays, so an old task does not jump up the lists.
    pub async fn record_missed_merge(
        &self,
        id: Uuid,
        revision: &str,
        merged_at: &str,
    ) -> Result<()> {
        sqlx::query(
            "update issues set merge_revision = ?, merged_at = ?, merge_checked_at = ?
              where id = ? and merged_at is null",
        )
        .bind(revision)
        .bind(merged_at)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Note that GitHub answered for this task and found no merge, so the
    /// repair does not ask again.
    pub async fn mark_merge_checked(&self, id: Uuid) -> Result<()> {
        sqlx::query("update issues set merge_checked_at = ? where id = ?")
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}
