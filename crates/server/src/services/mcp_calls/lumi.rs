//! What a Lumi question's job touched, read from its calls: the panel's
//! reading state and an answer's sources.

use super::McpCallService;
use anyhow::Result;
use uuid::Uuid;

/// A call by a Lumi job that named a task.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Touch {
    pub tool: String,
    pub issue_id: Uuid,
    pub key: String,
    pub title: String,
}

const TOUCH_COLUMNS: &str = "select c.tool, c.issue_id, i.issue_key as key, i.title
       from mcp_calls c join issues i on i.id = c.issue_id
      where c.lumi_job_id = ?";

impl McpCallService<'_> {
    /// The calls of the Lumi job `job` that worked and named a task, oldest
    /// first.
    pub async fn touched_by_job(&self, job: Uuid) -> Result<Vec<Touch>> {
        Ok(sqlx::query_as::<_, Touch>(&format!(
            "{TOUCH_COLUMNS} and c.ok = 1 order by c.created_at, c.rowid"
        ))
        .bind(job)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The task of the newest call of the Lumi job `job` that named one, while
    /// the job runs. A later call that names no task leaves this one showing.
    pub async fn reading_of_job(&self, job: Uuid) -> Result<Option<Touch>> {
        Ok(sqlx::query_as::<_, Touch>(&format!(
            "{TOUCH_COLUMNS}
                and exists (select 1 from runner_jobs j where j.id = c.lumi_job_id and j.status = 'running')
              order by c.created_at desc, c.rowid desc limit 1"
        ))
        .bind(job)
        .fetch_optional(&self.db.pool)
        .await?)
    }
}
