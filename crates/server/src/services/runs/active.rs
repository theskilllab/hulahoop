//! What an update reads before it takes the queue: the runs it would cut off.

use super::RunService;
use anyhow::Result;

/// A running run, named as a person would know it.
#[derive(sqlx::FromRow)]
pub struct ActiveRun {
    /// The task's key; empty when the task is gone.
    pub task: String,
    /// The task's title; empty when the task is gone.
    pub title: String,
    /// The agent's name; empty when the agent is gone.
    pub agent: String,
}

impl RunService<'_> {
    /// Every running run, oldest start first. A run whose task or agent is
    /// gone is still listed, so an update never cuts off one it did not show.
    pub async fn running_with_task(&self) -> Result<Vec<ActiveRun>> {
        Ok(sqlx::query_as::<_, ActiveRun>(
            "select coalesce(i.issue_key, '') as task, coalesce(i.title, '') as title,
                    coalesce(a.name, '') as agent
               from runs r
               left join issues i on i.id = r.issue_id
               left join agents a on a.id = r.agent_id
              where r.status = 'running'
              order by r.started_at, r.id",
        )
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Take `reason`, and its breakdown, off every queued run that carries
    /// it, leaving any other reason in place.
    pub async fn clear_wait_reason(&self, reason: &str) -> Result<()> {
        sqlx::query(
            "update runs set wait_reason = null, wait_detail = null where status = 'queued' and wait_reason = ?",
        )
        .bind(reason)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}
