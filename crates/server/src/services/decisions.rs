//! The questions a decision model was asked about a run, and what came of
//! each. Asking, and whether to act on an answer, is decided in
//! `decisions.rs`, which also holds the one field GraphQL works out for a
//! `Decision`.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_entity::decisions::{ActiveModel, Column};
use hulahoop_entity::prelude::Decisions;
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, Order, QueryFilter, QueryOrder, Select};
use serde::Serialize;
use uuid::Uuid;

mod rows;

/// One question a decision model was asked about a run, and what came of it.
#[derive(Debug, Clone, Serialize, SimpleObject)]
#[graphql(complex)]
pub struct Decision {
    pub id: Uuid,
    pub run_id: Uuid,
    /// `turn_ending`, `needs_person` or `failure`.
    pub kind: String,
    /// The model's answer; null when it gave none.
    pub answer: Option<String>,
    pub probability: Option<f64>,
    /// What Hulahoop's own reading said, when it had one.
    pub marker: Option<String>,
    /// True when Hulahoop acted on the model's answer.
    pub used: bool,
    pub model: String,
    pub latency_ms: i64,
    pub cost_usd: Option<f64>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// A question that was asked, to record. `used` starts false.
pub struct NewDecision<'a> {
    pub run_id: Uuid,
    pub issue_id: Uuid,
    pub kind: &'a str,
    /// The model's answer and how sure it was, when it gave one.
    pub answer: Option<&'a str>,
    pub probability: Option<f64>,
    /// What Hulahoop's own reading said, when it had one.
    pub marker: Option<&'a str>,
    pub model: &'a str,
    pub latency_ms: i64,
    pub cost_usd: Option<f64>,
    pub error: Option<&'a str>,
}

/// Reads and writes of decisions. It holds the database.
pub struct DecisionService<'a> {
    db: &'a Db,
}

impl<'a> DecisionService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Record a question and its answer, and return the record's id.
    pub async fn record(&self, new: NewDecision<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let row = ActiveModel {
            id: Set(id),
            run_id: Set(new.run_id),
            issue_id: Set(new.issue_id),
            kind: Set(new.kind.to_string()),
            answer: Set(new.answer.map(str::to_string)),
            probability: Set(new.probability),
            marker: Set(new.marker.map(str::to_string)),
            used: Set(0),
            model: Set(new.model.to_string()),
            latency_ms: Set(new.latency_ms),
            cost_usd: Set(new.cost_usd),
            error: Set(new.error.map(str::to_string)),
            created_at: Set(now_rfc3339()),
        };
        Decisions::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(id)
    }

    /// Mark that Hulahoop acted on a decision.
    pub async fn mark_used(&self, id: Uuid) -> Result<()> {
        Decisions::update_many()
            .col_expr(Column::Used, Expr::val(1))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Every question asked about a run, oldest first.
    pub async fn of_run(&self, run_id: Uuid) -> Result<Vec<Decision>> {
        oldest_first(run_id)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(Decision::try_from)
            .collect()
    }

    /// The reading of a turn that stopped it: the `used` decision of kind
    /// `turn_ending` or `needs_person` on a run, if any.
    pub async fn stopped_turn(&self, run_id: Uuid) -> Result<Option<Decision>> {
        oldest_first(run_id)
            .filter(Column::Used.eq(1))
            .filter(Column::Kind.is_in(["turn_ending", "needs_person"]))
            .one(&self.db.orm)
            .await?
            .map(Decision::try_from)
            .transpose()
    }
}

/// A run's decisions in the order they were recorded.
fn oldest_first(run_id: Uuid) -> Select<Decisions> {
    Decisions::find()
        .filter(Column::RunId.eq(run_id))
        .order_by_asc(Column::CreatedAt)
        .order_by(rowid(), Order::Asc)
}

fn rowid() -> Expr {
    Expr::cust("rowid")
}

#[cfg(test)]
mod tests;
