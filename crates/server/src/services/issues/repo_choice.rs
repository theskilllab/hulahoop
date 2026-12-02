//! The repository an agent chose for a task, while that choice stands. A
//! task has at most one.

use super::IssueService;
use anyhow::Result;
use sqlx::SqliteConnection;
use uuid::Uuid;

/// A choice of repository to record.
pub struct NewRepoChoice<'a> {
    pub issue_id: Uuid,
    pub repo_id: Uuid,
    pub run_id: Uuid,
    pub agent_id: Uuid,
    pub reason: &'a str,
    /// The task's status when the choice was made.
    pub status: &'a str,
    pub at: &'a str,
}

impl IssueService<'_> {
    /// Record the choice of a repository, replacing an earlier one, inside
    /// the transaction that puts the task in that repository.
    pub async fn set_repo_choice_in(
        connection: &mut SqliteConnection,
        choice: NewRepoChoice<'_>,
    ) -> Result<()> {
        sqlx::query(
            "insert or replace into issue_repo_choices (issue_id, repo_id, run_id, agent_id, reason, status, created_at)
             values (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(choice.issue_id)
        .bind(choice.repo_id)
        .bind(choice.run_id)
        .bind(choice.agent_id)
        .bind(choice.reason)
        .bind(choice.status)
        .bind(choice.at)
        .execute(connection)
        .await?;
        Ok(())
    }

    /// The repository chosen for a task while it was in `status`, and the
    /// agent that chose it.
    pub async fn repo_choice_made_in(
        &self,
        id: Uuid,
        status: &str,
    ) -> Result<Option<(Uuid, Uuid)>> {
        Ok(sqlx::query_as(
            "select repo_id, agent_id from issue_repo_choices where issue_id = ? and status = ?",
        )
        .bind(id)
        .bind(status)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Who chose a task's repository, why and when: `(agent's name, reason,
    /// time as stored)`. The name is `None` when the agent is gone.
    pub async fn repo_choice(&self, id: Uuid) -> Result<Option<(Option<String>, String, String)>> {
        Ok(sqlx::query_as(
            "select a.name, c.reason, c.created_at from issue_repo_choices c
               left join agents a on a.id = c.agent_id where c.issue_id = ?",
        )
        .bind(id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Forget the choice of a task's repository.
    pub async fn forget_repo_choice(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from issue_repo_choices where issue_id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Forget the choice inside the transaction that takes the task out of
    /// its repository.
    pub async fn forget_repo_choice_in(connection: &mut SqliteConnection, id: Uuid) -> Result<()> {
        sqlx::query("delete from issue_repo_choices where issue_id = ?")
            .bind(id)
            .execute(connection)
            .await?;
        Ok(())
    }
}
