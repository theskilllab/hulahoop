//! What a parent's status is derived from: where each of its sub-tasks
//! stands. The rule is the engine's (`parents/derive.rs`); these are the
//! reads it needs.

use super::sub_tasks::in_order;
use super::IssueLinkService;
use anyhow::Result;
use hulahoop_entity::issue_links::{Column, Relation};
use hulahoop_entity::prelude::{IssueLinks, Issues, Runs};
use hulahoop_entity::{issues, runs};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{
    ColumnTrait, EntityTrait, FromQueryResult, JoinType, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait,
};
use uuid::Uuid;

/// One sub-task as the derivation reads it.
#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
pub struct SubStanding {
    pub id: Uuid,
    pub issue_key: String,
    pub status: String,
    /// A runner claimed one of its runs. A queued run alone does not count,
    /// as every queued sub-task has one.
    pub worked: bool,
}

/// Whether a runner claimed a run of the task (`issues`).
fn worked() -> Expr {
    Expr::exists(
        Query::select()
            .expr(Expr::val(1))
            .from(Runs)
            .and_where(
                Expr::col((Runs, runs::Column::IssueId)).equals((Issues, issues::Column::Id)),
            )
            .and_where(Expr::col((Runs, runs::Column::StartedAt)).is_not_null())
            .to_owned(),
    )
}

impl IssueLinkService<'_> {
    /// Where each of `parent`'s sub-tasks stands, in order, cancelled ones
    /// included.
    pub async fn sub_task_standings(&self, parent: Uuid) -> Result<Vec<SubStanding>> {
        let children = IssueLinks::find()
            .select_only()
            .column(issues::Column::Id)
            .column(issues::Column::IssueKey)
            .column(issues::Column::Status)
            .column_as(worked(), "worked")
            .join(JoinType::InnerJoin, Relation::Issues1.def())
            .filter(Column::LinkedId.eq(parent))
            .filter(Column::Kind.eq("part_of"));
        Ok(in_order(children)
            .into_model::<SubStanding>()
            .all(&self.db.orm)
            .await?)
    }

    /// Every task that has a sub-task.
    pub async fn parents(&self) -> Result<Vec<Uuid>> {
        Ok(IssueLinks::find()
            .select_only()
            .column(Column::LinkedId)
            .distinct()
            .filter(Column::Kind.eq("part_of"))
            .order_by_asc(Column::LinkedId)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }
}
