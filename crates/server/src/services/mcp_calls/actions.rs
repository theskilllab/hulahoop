//! The calls Lumi made, with the task each touched and the person it acted
//! for: what Lumi's action list and a task's activity are built from.
//!
//! Which tools change something is declared in Rust, not in the database, so
//! these reads return every matching call and the caller keeps the changing
//! ones.

use super::McpCallService;
use crate::db::now_rfc3339;
use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

/// A call by Lumi, with the task it touched and the person it acted for.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LumiCall {
    pub id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub issue_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    /// `run`, `person` or `lumi`.
    pub caller: String,
    pub tool: String,
    /// The call's arguments as JSON, cut to 4096 bytes.
    pub arguments: String,
    pub ok: bool,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    /// The inverse person tool call as JSON `{"tool", "arguments"}`, when
    /// the call can be put back.
    pub undo: Option<String>,
    /// When a person put the change back.
    pub undone_at: Option<DateTime<Utc>>,
    /// The touched task's key; null when it touched none or is gone.
    pub key: Option<String>,
    pub title: Option<String>,
    /// The person's name; null once they are gone.
    pub user_name: Option<String>,
}

const CALL_COLUMNS: &str = "select c.id, c.workspace_id, c.issue_id, c.user_id, c.caller, c.tool,
            c.arguments, c.ok, c.error, c.created_at, c.undo, c.undone_at, i.issue_key as key, i.title, u.name as user_name
       from mcp_calls c
       left join issues i on i.id = c.issue_id
       left join users u on u.id = c.user_id";

impl McpCallService<'_> {
    /// Every call the Lumi job `job` made, worked or refused, oldest first.
    pub async fn actions_of_job(&self, job: Uuid) -> Result<Vec<LumiCall>> {
        Ok(sqlx::query_as::<_, LumiCall>(AssertSqlSafe(format!(
            "{CALL_COLUMNS}
              where c.lumi_job_id = ?
              order by c.created_at, c.rowid"
        )))
        .bind(job)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The calls Lumi made on the task `issue` that worked and were not
    /// undone, leaving out its comments (the thread shows those), oldest
    /// first.
    pub async fn actions_on_task(&self, issue: Uuid) -> Result<Vec<LumiCall>> {
        Ok(sqlx::query_as::<_, LumiCall>(AssertSqlSafe(format!(
            "{CALL_COLUMNS}
              where c.issue_id = ? and c.caller = 'lumi' and c.ok = 1 and c.tool <> 'comment'
                and c.undone_at is null
              order by c.created_at, c.rowid"
        )))
        .bind(issue)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The call `id`, whoever made it: the caller judges whether it may be
    /// undone.
    pub async fn lumi_call(&self, id: Uuid) -> Result<Option<LumiCall>> {
        Ok(
            sqlx::query_as::<_, LumiCall>(AssertSqlSafe(format!("{CALL_COLUMNS} where c.id = ?")))
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// Mark the call `id` undone, unless it already is. True when this
    /// claim won, so two presses of Undo run the inverse once.
    pub async fn claim_undo(&self, id: Uuid) -> Result<bool> {
        let done =
            sqlx::query("update mcp_calls set undone_at = ? where id = ? and undone_at is null")
                .bind(now_rfc3339())
                .bind(id)
                .execute(&self.db.pool)
                .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Give back a claim whose inverse call was refused, so the change can
    /// be undone again.
    pub async fn release_undo(&self, id: Uuid) -> Result<()> {
        sqlx::query("update mcp_calls set undone_at = null where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}
