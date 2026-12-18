//! A memory as it is read: its row joined to the key of the task it came
//! from, turned into what the service hands out.

use crate::model::Memory;
use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::issues;
use hulahoop_entity::memories::{Column, Relation};
use hulahoop_entity::prelude::Memories;
use sea_orm::sea_query::{Expr, SimpleExpr};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, FromQueryResult, JoinType, QuerySelect, RelationTrait,
    Select,
};
use uuid::Uuid;

/// The columns of a memory, with its source task's key.
#[derive(FromQueryResult)]
pub(super) struct Row {
    id: Uuid,
    workspace_id: Uuid,
    scope: String,
    scope_ref: String,
    kind: String,
    title: String,
    body: String,
    source_issue_id: Option<Uuid>,
    source_issue_key: Option<String>,
    source_run_id: Option<Uuid>,
    author: String,
    created_at: String,
    updated_at: String,
    last_used_at: Option<String>,
    use_count: i64,
    replaced_by: Option<Uuid>,
    archived_at: Option<String>,
    private_to: Option<Uuid>,
}

impl TryFrom<Row> for Memory {
    type Error = anyhow::Error;

    fn try_from(row: Row) -> Result<Self> {
        Ok(Memory {
            created_at: stored_time(&row.created_at, "a memory's created_at")?,
            updated_at: stored_time(&row.updated_at, "a memory's updated_at")?,
            last_used_at: optional_time(row.last_used_at, "a memory's last_used_at")?,
            archived_at: optional_time(row.archived_at, "a memory's archived_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            scope: row.scope,
            scope_ref: row.scope_ref,
            kind: row.kind,
            title: row.title,
            body: row.body,
            source_issue_id: row.source_issue_id,
            source_issue_key: row.source_issue_key,
            source_run_id: row.source_run_id,
            author: row.author,
            use_count: row.use_count,
            replaced_by: row.replaced_by,
            private_to: row.private_to,
        })
    }
}

fn optional_time(text: Option<String>, what: &str) -> Result<Option<DateTime<Utc>>> {
    text.map(|text| stored_time(&text, what)).transpose()
}

/// Every memory with its source task's key; callers add filters and read it
/// with `.into_model::<Row>()`.
pub(super) fn joined() -> Select<Memories> {
    Memories::find()
        .join(JoinType::LeftJoin, Relation::Issues.def())
        .column_as(issues::Column::IssueKey, "source_issue_key")
}

/// A note that has been neither replaced nor archived.
pub(super) fn live() -> Condition {
    Condition::all()
        .add(Column::ReplacedBy.is_null())
        .add(Column::ArchivedAt.is_null())
}

/// SQLite's `rowid` of a memory, named with its table: the joined selects
/// read other tables that have one too.
pub(super) fn rowid() -> SimpleExpr {
    Expr::cust("\"memories\".\"rowid\"")
}

/// Rows turned into memories, in the order they came.
pub(super) fn memories(rows: Vec<Row>) -> Result<Vec<Memory>> {
    rows.into_iter().map(Memory::try_from).collect()
}
