//! Tasks an agent proposed: follow-ups, bugs it noticed, debt. A proposal is
//! not a task. It waits apart from the board until a person accepts it, which
//! files a task, or dismisses it.
//!
//! This is storage. What accepting one does is decided in `proposals.rs`.

use crate::db::{now_rfc3339, Db};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{AssertSqlSafe, FromRow};
use uuid::Uuid;

/// The states a proposal is in: waiting, turned into a task, or turned down.
pub const STATES: [&str; 3] = ["open", "accepted", "dismissed"];

/// One proposed task, with where it came from.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct TaskProposal {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub project_id: Option<Uuid>,
    /// The task the agent was working on when it proposed this.
    pub issue_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    pub title: String,
    pub body: String,
    pub reason: String,
    pub state: String,
    /// The task an accepted proposal became.
    pub task_id: Option<Uuid>,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// A proposal with the names a person reads it by: its agent's, and the key
/// and title of the task it came from and of the task it became.
#[derive(Debug, Clone, FromRow)]
pub struct Listed {
    #[sqlx(flatten)]
    pub proposal: TaskProposal,
    pub proposed_by: Option<String>,
    pub from_key: Option<String>,
    pub from_title: Option<String>,
    pub task_key: Option<String>,
    pub task_title: Option<String>,
}

/// The read behind `Listed`: one query, so a list of dozens costs no lookups
/// per row.
const LISTED: &str = "select p.*, a.name as proposed_by,
        f.issue_key as from_key, f.title as from_title,
        t.issue_key as task_key, t.title as task_title
   from task_proposals p
   left join agents a on a.id = p.agent_id
   left join issues f on f.id = p.issue_id
   left join issues t on t.id = p.task_id";

/// A proposal to file.
pub struct NewTaskProposal<'a> {
    pub workspace_id: Uuid,
    pub project_id: Option<Uuid>,
    pub issue_id: Uuid,
    pub run_id: Uuid,
    pub agent_id: Uuid,
    pub title: &'a str,
    pub body: &'a str,
    pub reason: &'a str,
}

/// Reads and writes of proposals. It holds the database.
pub struct TaskProposalService<'a> {
    db: &'a Db,
}

impl<'a> TaskProposalService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One proposal, or `None` when there is no such proposal.
    pub async fn find(&self, id: Uuid) -> Result<Option<TaskProposal>> {
        Ok(
            sqlx::query_as::<_, TaskProposal>("select * from task_proposals where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// One proposal. An error when there is no such proposal.
    pub async fn get(&self, id: Uuid) -> Result<TaskProposal> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("no such proposal: {id}"))
    }

    /// A workspace's proposals in one state, newest first.
    pub async fn list(&self, workspace_id: Uuid, state: &str) -> Result<Vec<TaskProposal>> {
        Ok(sqlx::query_as::<_, TaskProposal>(
            "select * from task_proposals where workspace_id = ? and state = ?
              order by created_at desc, id desc",
        )
        .bind(workspace_id)
        .bind(state)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A workspace's proposals in one state, newest first, with the names
    /// they are read by.
    pub async fn listed(&self, workspace_id: Uuid, state: &str) -> Result<Vec<Listed>> {
        Ok(sqlx::query_as::<_, Listed>(AssertSqlSafe(format!(
            "{LISTED} where p.workspace_id = ? and p.state = ?
              order by p.created_at desc, p.id desc"
        )))
        .bind(workspace_id)
        .bind(state)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The proposal a task was filed from, or `None` for a task no proposal
    /// became.
    pub async fn of_task(&self, task_id: Uuid) -> Result<Option<Listed>> {
        Ok(sqlx::query_as::<_, Listed>(AssertSqlSafe(format!(
            "{LISTED} where p.task_id = ? limit 1"
        )))
        .bind(task_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// File a proposal as open and return it.
    pub async fn create(&self, new: NewTaskProposal<'_>) -> Result<TaskProposal> {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into task_proposals (id, workspace_id, project_id, issue_id, run_id, agent_id, title, body, reason, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(new.workspace_id)
        .bind(new.project_id)
        .bind(new.issue_id)
        .bind(new.run_id)
        .bind(new.agent_id)
        .bind(new.title)
        .bind(new.body)
        .bind(new.reason)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        self.get(id).await
    }

    /// The proposal a run filed, or `None` before it filed one.
    pub async fn of_run(&self, run_id: Uuid) -> Result<Option<TaskProposal>> {
        Ok(sqlx::query_as::<_, TaskProposal>(
            "select * from task_proposals where run_id = ?
              order by created_at, id limit 1",
        )
        .bind(run_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// A project's open proposals, newest first, at most `limit`. `None` is
    /// the proposals that belong to no project.
    pub async fn open_in(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<Listed>> {
        Ok(sqlx::query_as::<_, Listed>(AssertSqlSafe(format!(
            "{LISTED} where p.workspace_id = ? and p.project_id is ? and p.state = 'open'
              order by p.created_at desc, p.id desc limit ?"
        )))
        .bind(workspace_id)
        .bind(project_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many open proposals `open_in` would list without a limit.
    pub async fn count_open_in(&self, workspace_id: Uuid, project_id: Option<Uuid>) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from task_proposals
              where workspace_id = ? and project_id is ? and state = 'open'",
        )
        .bind(workspace_id)
        .bind(project_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// A proposal with this title that is still open or was dismissed, letters
    /// compared without case. An accepted one does not count: its task is
    /// what stands for it now.
    pub async fn standing(&self, workspace_id: Uuid, title: &str) -> Result<Option<TaskProposal>> {
        Ok(sqlx::query_as::<_, TaskProposal>(
            "select * from task_proposals
              where workspace_id = ? and lower(title) = lower(?) and state in ('open', 'dismissed')
              order by created_at desc limit 1",
        )
        .bind(workspace_id)
        .bind(title)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Take an open proposal out of the open ones, as `state`, for the person
    /// who decided. `false` when it was no longer open: of two people who
    /// decide at once, one does.
    pub async fn decide(&self, id: Uuid, state: &str, decided_by: Uuid) -> Result<bool> {
        let updated = sqlx::query(
            "update task_proposals set state = ?, decided_by = ?, decided_at = ?
              where id = ? and state = 'open'",
        )
        .bind(state)
        .bind(decided_by)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// Record the task an accepted proposal became.
    pub async fn set_task(&self, id: Uuid, task_id: Uuid) -> Result<()> {
        sqlx::query("update task_proposals set task_id = ? where id = ?")
            .bind(task_id)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Put a proposal back among the open ones: accepting it failed before a
    /// task was filed.
    pub async fn reopen(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "update task_proposals set state = 'open', decided_by = null, decided_at = null
              where id = ? and task_id is null",
        )
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
