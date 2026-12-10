//! The calls Lumi made, with the task each touched and the person it acted
//! for: what Lumi's action list and a task's activity are built from.
//!
//! Which tools change something is declared in Rust, not in the database, so
//! these reads return every matching call and the caller keeps the changing
//! ones.

use super::McpCallService;
use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// A call by Lumi, with the task it touched and the person it acted for.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LumiCall {
    pub id: Uuid,
    pub issue_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub tool: String,
    /// The call's arguments as JSON, cut to 4096 bytes.
    pub arguments: String,
    pub ok: bool,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    /// The touched task's key; null when it touched none or is gone.
    pub key: Option<String>,
    pub title: Option<String>,
    /// The person's name; null once they are gone.
    pub user_name: Option<String>,
}

const CALL_COLUMNS: &str = "select c.id, c.issue_id, c.user_id, c.tool, c.arguments, c.ok, c.error,
            c.created_at, i.issue_key as key, i.title, u.name as user_name
       from mcp_calls c
       left join issues i on i.id = c.issue_id
       left join users u on u.id = c.user_id";

impl McpCallService<'_> {
    /// Every call the Lumi job `job` made, worked or refused, oldest first.
    pub async fn actions_of_job(&self, job: Uuid) -> Result<Vec<LumiCall>> {
        Ok(sqlx::query_as::<_, LumiCall>(&format!(
            "{CALL_COLUMNS}
              where c.lumi_job_id = ?
              order by c.created_at, c.rowid"
        ))
        .bind(job)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The calls Lumi made on the task `issue` that worked, leaving out its
    /// comments (the thread shows those), oldest first.
    pub async fn actions_on_task(&self, issue: Uuid) -> Result<Vec<LumiCall>> {
        Ok(sqlx::query_as::<_, LumiCall>(&format!(
            "{CALL_COLUMNS}
              where c.issue_id = ? and c.caller = 'lumi' and c.ok = 1 and c.tool <> 'comment'
              order by c.created_at, c.rowid"
        ))
        .bind(issue)
        .fetch_all(&self.db.pool)
        .await?)
    }
}
