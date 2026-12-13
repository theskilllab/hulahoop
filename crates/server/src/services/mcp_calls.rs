//! The log of calls to Hulahoop's MCP tools: who called which tool, with
//! what, and whether it worked.

use crate::db::{now_rfc3339, Db};
use crate::model::McpCall;
use anyhow::Result;
use uuid::Uuid;

mod actions;
mod lumi;

pub use actions::LumiCall;
pub use lumi::{ArtifactTouch, Touch};

/// A call to record.
pub struct NewMcpCall<'a> {
    pub workspace_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub issue_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    /// The Lumi job that made the call, when Lumi made it.
    pub lumi_job_id: Option<Uuid>,
    /// `run`, `person` or `lumi`.
    pub caller: &'a str,
    pub tool: &'a str,
    /// The arguments as JSON, already cut to the size that is kept.
    pub arguments: &'a str,
    /// Why the call failed. `None` for a call that worked.
    pub error: Option<&'a str>,
    /// The inverse person tool call as JSON `{"tool", "arguments"}`, never
    /// cut; only on a call that worked and can be put back.
    pub undo: Option<&'a str>,
    /// The artifact a `read_artifact` call read; only on a call that worked.
    pub artifact_id: Option<Uuid>,
}

/// Reads and writes of the call log. It holds the database.
pub struct McpCallService<'a> {
    db: &'a Db,
}

impl<'a> McpCallService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Add a call to the log.
    pub async fn record(&self, call: NewMcpCall<'_>) -> Result<()> {
        sqlx::query(
            "insert into mcp_calls (id, workspace_id, run_id, issue_id, user_id, lumi_job_id, caller, tool, arguments, ok, error, undo, artifact_id, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(call.workspace_id)
        .bind(call.run_id)
        .bind(call.issue_id)
        .bind(call.user_id)
        .bind(call.lumi_job_id)
        .bind(call.caller)
        .bind(call.tool)
        .bind(call.arguments)
        .bind(call.error.is_none())
        .bind(call.error)
        .bind(call.undo)
        .bind(call.artifact_id)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The newest `limit` calls about a task, a run, or both when both are
    /// named.
    pub async fn list(
        &self,
        issue_id: Option<Uuid>,
        run_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<McpCall>> {
        Ok(sqlx::query_as::<_, McpCall>(
            "select id, run_id, issue_id, user_id, caller, tool, arguments, ok, error, created_at
               from mcp_calls
              where (? is null or issue_id = ?) and (? is null or run_id = ?)
              order by created_at desc, rowid desc limit ?",
        )
        .bind(issue_id)
        .bind(issue_id)
        .bind(run_id)
        .bind(run_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

#[cfg(test)]
mod tests;
