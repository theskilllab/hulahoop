//! What a Lumi question's job touched, read from its calls: the panel's
//! reading state and an answer's sources.

use super::McpCallService;
use anyhow::Result;
use sqlx::AssertSqlSafe;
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
        Ok(sqlx::query_as::<_, Touch>(AssertSqlSafe(format!(
            "{TOUCH_COLUMNS} and c.ok = 1 order by c.created_at, c.rowid"
        )))
        .bind(job)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many calls the Lumi job `job` made, refused ones included.
    pub async fn calls_of_job(&self, job: Uuid) -> Result<i64> {
        Ok(
            sqlx::query_scalar("select count(*) from mcp_calls where lumi_job_id = ?")
                .bind(job)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    /// How many calls of `tool` by the Lumi job `job` worked.
    pub async fn worked_in_job(&self, job: Uuid, tool: &str) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from mcp_calls where lumi_job_id = ? and tool = ? and ok = 1",
        )
        .bind(job)
        .bind(tool)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The task of the newest call of the Lumi job `job` that named one, while
    /// the job runs. A later call that names no task leaves this one showing.
    pub async fn reading_of_job(&self, job: Uuid) -> Result<Option<Touch>> {
        Ok(sqlx::query_as::<_, Touch>(AssertSqlSafe(format!(
            "{TOUCH_COLUMNS}
                and exists (select 1 from runner_jobs j where j.id = c.lumi_job_id and j.status = 'running')
              order by c.created_at desc, c.rowid desc limit 1"
        )))
        .bind(job)
        .fetch_optional(&self.db.pool)
        .await?)
    }
}

/// An artifact a Lumi job read with `read_artifact`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ArtifactTouch {
    pub artifact_id: Uuid,
    pub workspace_id: Uuid,
    pub title: String,
    pub milestone_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub issue_id: Option<Uuid>,
}

impl McpCallService<'_> {
    /// The artifacts the Lumi job `job` read, one row a read, oldest first.
    /// An artifact deleted since is left out.
    pub async fn artifacts_read_by_job(&self, job: Uuid) -> Result<Vec<ArtifactTouch>> {
        Ok(sqlx::query_as::<_, ArtifactTouch>(
            "select c.artifact_id, a.workspace_id, a.title, a.milestone_id, a.project_id, a.issue_id
               from mcp_calls c join artifacts a on a.id = c.artifact_id
              where c.lumi_job_id = ? and c.ok = 1 and c.tool = 'read_artifact'
              order by c.created_at, c.rowid",
        )
        .bind(job)
        .fetch_all(&self.db.pool)
        .await?)
    }
}
