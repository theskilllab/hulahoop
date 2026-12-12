//! What the two pull request actions write straight into the cache, without
//! waiting for a sync to read it back.

use super::PullRequestService;
use crate::db::now_rfc3339;
use anyhow::Result;
use uuid::Uuid;

impl PullRequestService<'_> {
    /// Marks CI as running on a pull request whose failed checks GitHub was
    /// just asked to run again. `running` is the stored word for running,
    /// which the caller owns.
    pub async fn mark_ci_running(&self, repo_id: Uuid, number: i64, running: &str) -> Result<()> {
        sqlx::query(
            "update pull_requests set ci_state = ?, ci_checked_at = ?
              where repo_id = ? and number = ?",
        )
        .bind(running)
        .bind(now_rfc3339())
        .bind(repo_id)
        .bind(number)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}
