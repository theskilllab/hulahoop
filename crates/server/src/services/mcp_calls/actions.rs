//! The calls Lumi made, with the task each touched and the person it acted
//! for: what Lumi's action list and a task's activity are built from.
//!
//! Which tools change something is declared in Rust, not in the database, so
//! these reads return every matching call and the caller keeps the changing
//! ones.

use super::rows::CallRow;
use super::{rowid, McpCallService};
use crate::db::now_rfc3339;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::mcp_calls::{Column, Relation};
use hulahoop_entity::prelude::McpCalls;
use hulahoop_entity::{issues, users};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, Order, QueryFilter, QueryOrder, QuerySelect, RelationTrait,
    Select,
};
use uuid::Uuid;

/// A call by Lumi, with the task it touched and the person it acted for.
#[derive(Debug, Clone)]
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

/// Every call with the task it touched and the person it acted for, read
/// with `.into_model::<CallRow>()`.
fn calls() -> Select<McpCalls> {
    McpCalls::find()
        .join(JoinType::LeftJoin, Relation::Issues.def())
        .join(JoinType::LeftJoin, Relation::Users.def())
        .column_as(issues::Column::IssueKey, "key")
        .column_as(issues::Column::Title, "title")
        .column_as(users::Column::Name, "user_name")
}

fn lumi_calls(rows: Vec<CallRow>) -> Result<Vec<LumiCall>> {
    rows.into_iter().map(LumiCall::try_from).collect()
}

impl McpCallService<'_> {
    /// Every call the Lumi job `job` made, worked or refused, oldest first.
    pub async fn actions_of_job(&self, job: Uuid) -> Result<Vec<LumiCall>> {
        let rows = calls()
            .filter(Column::LumiJobId.eq(job))
            .order_by_asc(Column::CreatedAt)
            .order_by(rowid(), Order::Asc)
            .into_model::<CallRow>()
            .all(&self.db.orm)
            .await?;
        lumi_calls(rows)
    }

    /// The calls Lumi made on the task `issue` that worked and were not
    /// undone, leaving out its comments (the thread shows those), oldest
    /// first.
    pub async fn actions_on_task(&self, issue: Uuid) -> Result<Vec<LumiCall>> {
        let rows = calls()
            .filter(Column::IssueId.eq(issue))
            .filter(Column::Caller.eq("lumi"))
            .filter(Column::Ok.eq(1))
            .filter(Column::Tool.ne("comment"))
            .filter(Column::UndoneAt.is_null())
            .order_by_asc(Column::CreatedAt)
            .order_by(rowid(), Order::Asc)
            .into_model::<CallRow>()
            .all(&self.db.orm)
            .await?;
        lumi_calls(rows)
    }

    /// The call `id`, whoever made it: the caller judges whether it may be
    /// undone.
    pub async fn lumi_call(&self, id: Uuid) -> Result<Option<LumiCall>> {
        calls()
            .filter(Column::Id.eq(id))
            .into_model::<CallRow>()
            .one(&self.db.orm)
            .await?
            .map(LumiCall::try_from)
            .transpose()
    }

    /// Mark the call `id` undone, unless it already is. True when this
    /// claim won, so two presses of Undo run the inverse once.
    pub async fn claim_undo(&self, id: Uuid) -> Result<bool> {
        let done = McpCalls::update_many()
            .col_expr(Column::UndoneAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::UndoneAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(done.rows_affected == 1)
    }

    /// Give back a claim whose inverse call was refused, so the change can
    /// be undone again.
    pub async fn release_undo(&self, id: Uuid) -> Result<()> {
        McpCalls::update_many()
            .col_expr(Column::UndoneAt, Expr::val(Option::<String>::None))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}
