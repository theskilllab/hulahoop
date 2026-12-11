//! The pointer from a task to Lumi's open question on it. The column holds at
//! most one question, which is what keeps Lumi to one open question per task.

use super::IssueService;
use anyhow::Result;
use sqlx::SqliteConnection;
use uuid::Uuid;

impl IssueService<'_> {
    /// Open `comment` as the task's Lumi question, inside the caller's
    /// transaction. False when another question is already open.
    pub async fn claim_lumi_question_in(
        connection: &mut SqliteConnection,
        issue: Uuid,
        comment: Uuid,
    ) -> Result<bool> {
        let changed = sqlx::query(
            "update issues set lumi_question_id = ? where id = ? and lumi_question_id is null",
        )
        .bind(comment)
        .bind(issue)
        .execute(connection)
        .await?
        .rows_affected();
        Ok(changed > 0)
    }

    /// Close the task's Lumi question `comment`. True when this call closed
    /// it; false when it was no longer open.
    pub async fn release_lumi_question(&self, issue: Uuid, comment: Uuid) -> Result<bool> {
        let changed = sqlx::query(
            "update issues set lumi_question_id = null where id = ? and lumi_question_id = ?",
        )
        .bind(issue)
        .bind(comment)
        .execute(&self.db.pool)
        .await?
        .rows_affected();
        Ok(changed > 0)
    }

    /// Reopen `comment` after its answer could not be stored, unless another
    /// question was opened in between.
    pub async fn restore_lumi_question(&self, issue: Uuid, comment: Uuid) -> Result<()> {
        sqlx::query(
            "update issues set lumi_question_id = ? where id = ? and lumi_question_id is null",
        )
        .bind(comment)
        .bind(issue)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}
