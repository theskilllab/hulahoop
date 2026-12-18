//! Stored call rows turned into what the service hands out.

use super::LumiCall;
use crate::model::McpCall;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::mcp_calls::Model;
use sea_orm::FromQueryResult;
use uuid::Uuid;

impl TryFrom<Model> for McpCall {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(McpCall {
            created_at: stored_time(&row.created_at, "an MCP call's created_at")?,
            id: row.id,
            run_id: row.run_id,
            issue_id: row.issue_id,
            user_id: row.user_id,
            caller: row.caller,
            tool: row.tool,
            arguments: row.arguments,
            ok: row.ok != 0,
            error: row.error,
        })
    }
}

/// A call as `calls()` reads it: the call, the touched task's key and title
/// and the person's name.
#[derive(FromQueryResult)]
pub(super) struct CallRow {
    id: Uuid,
    workspace_id: Option<Uuid>,
    issue_id: Option<Uuid>,
    user_id: Option<Uuid>,
    caller: String,
    tool: String,
    arguments: String,
    ok: i64,
    error: Option<String>,
    created_at: String,
    undo: Option<String>,
    undone_at: Option<String>,
    key: Option<String>,
    title: Option<String>,
    user_name: Option<String>,
}

impl TryFrom<CallRow> for LumiCall {
    type Error = anyhow::Error;

    fn try_from(row: CallRow) -> Result<Self> {
        Ok(LumiCall {
            created_at: stored_time(&row.created_at, "an MCP call's created_at")?,
            undone_at: row
                .undone_at
                .map(|text| stored_time(&text, "an MCP call's undone_at"))
                .transpose()?,
            id: row.id,
            workspace_id: row.workspace_id,
            issue_id: row.issue_id,
            user_id: row.user_id,
            caller: row.caller,
            tool: row.tool,
            arguments: row.arguments,
            ok: row.ok != 0,
            error: row.error,
            undo: row.undo,
            key: row.key,
            title: row.title,
            user_name: row.user_name,
        })
    }
}
