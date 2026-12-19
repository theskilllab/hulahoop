//! What an update reads before it takes the queue: the runs it would cut off.

use super::RunService;
use anyhow::Result;
use hulahoop_entity::prelude::{Agents, Issues, Runs};
use hulahoop_entity::{agents, issues, runs};
use runs::Column;
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect, RelationTrait,
};

/// A running run, named as a person would know it.
pub struct ActiveRun {
    /// The task's key; empty when the task is gone.
    pub task: String,
    /// The task's title; empty when the task is gone.
    pub title: String,
    /// The agent's name; empty when the agent is gone.
    pub agent: String,
}

impl RunService<'_> {
    /// Every running run, oldest start first. A run whose task or agent is
    /// gone is still listed, so an update never cuts off one it did not show.
    pub async fn running_with_task(&self) -> Result<Vec<ActiveRun>> {
        let rows: Vec<(String, String, String)> = Runs::find()
            .select_only()
            .expr(or_empty(Expr::col((Issues, issues::Column::IssueKey))))
            .expr(or_empty(Expr::col((Issues, issues::Column::Title))))
            .expr(or_empty(Expr::col((Agents, agents::Column::Name))))
            .join(JoinType::LeftJoin, runs::Relation::Issues.def())
            .join(JoinType::LeftJoin, runs::Relation::Agents.def())
            .filter(Column::Status.eq("running"))
            .order_by_asc(Column::StartedAt)
            .order_by_asc(Column::Id)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(task, title, agent)| ActiveRun { task, title, agent })
            .collect())
    }

    /// Take `reason`, and its breakdown, off every queued run that carries
    /// it, leaving any other reason in place.
    pub async fn clear_wait_reason(&self, reason: &str) -> Result<()> {
        Runs::update_many()
            .col_expr(Column::WaitReason, Expr::val(None::<String>))
            .col_expr(Column::WaitDetail, Expr::val(None::<String>))
            .filter(Column::Status.eq("queued"))
            .filter(Column::WaitReason.eq(reason))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// `value`, or the empty text when it is NULL.
fn or_empty(value: Expr) -> Expr {
    Func::coalesce([value, Expr::val("")]).into()
}
