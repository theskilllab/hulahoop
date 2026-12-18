//! The log of calls to Hulahoop's MCP tools: who called which tool, with
//! what, and whether it worked.

use crate::db::{now_rfc3339, Db};
use crate::model::McpCall;
use crate::services::stored::row_limit;
use anyhow::Result;
use hulahoop_entity::mcp_calls::{ActiveModel, Column};
use hulahoop_entity::prelude::McpCalls;
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, Order, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

mod actions;
mod lumi;
mod rows;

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
        let row = ActiveModel {
            id: Set(Uuid::now_v7()),
            workspace_id: Set(call.workspace_id),
            run_id: Set(call.run_id),
            issue_id: Set(call.issue_id),
            user_id: Set(call.user_id),
            lumi_job_id: Set(call.lumi_job_id),
            caller: Set(call.caller.to_string()),
            tool: Set(call.tool.to_string()),
            arguments: Set(call.arguments.to_string()),
            ok: Set(i64::from(call.error.is_none())),
            error: Set(call.error.map(str::to_string)),
            undo: Set(call.undo.map(str::to_string)),
            artifact_id: Set(call.artifact_id),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        McpCalls::insert(row)
            .exec_without_returning(&self.db.orm)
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
        let mut calls = McpCalls::find();
        if let Some(issue_id) = issue_id {
            calls = calls.filter(Column::IssueId.eq(issue_id));
        }
        if let Some(run_id) = run_id {
            calls = calls.filter(Column::RunId.eq(run_id));
        }
        calls
            .order_by_desc(Column::CreatedAt)
            .order_by(rowid(), Order::Desc)
            .limit(row_limit(limit))
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(McpCall::try_from)
            .collect()
    }
}

/// A call's `rowid`, named with its table: the joined tables have one too,
/// and SeaORM never aliases the base table.
fn rowid() -> Expr {
    Expr::cust("mcp_calls.rowid")
}

#[cfg(test)]
mod tests;
