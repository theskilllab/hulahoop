//! The questions a decision model was asked about a run, and what came of
//! each. Asking, and whether to act on an answer, is decided in
//! `decisions.rs`, which also holds the one field GraphQL works out for a
//! `Decision`.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::FromRow;
use uuid::Uuid;

/// One question a decision model was asked about a run, and what came of it.
#[derive(Debug, Clone, Serialize, SimpleObject, FromRow)]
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
        sqlx::query(
            "insert into decisions (id, run_id, issue_id, kind, answer, probability, marker, used, model, latency_ms, cost_usd, error, created_at)
             values (?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(new.run_id)
        .bind(new.issue_id)
        .bind(new.kind)
        .bind(new.answer)
        .bind(new.probability)
        .bind(new.marker)
        .bind(new.model)
        .bind(new.latency_ms)
        .bind(new.cost_usd)
        .bind(new.error)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// Mark that Hulahoop acted on a decision.
    pub async fn mark_used(&self, id: Uuid) -> Result<()> {
        sqlx::query("update decisions set used = 1 where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Every question asked about a run, oldest first.
    pub async fn of_run(&self, run_id: Uuid) -> Result<Vec<Decision>> {
        Ok(sqlx::query_as::<_, Decision>(
            "select id, run_id, kind, answer, probability, marker, used, model, latency_ms, cost_usd, error, created_at
               from decisions where run_id = ? order by created_at, rowid",
        )
        .bind(run_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The reading of a turn that stopped it: the `used` decision of kind
    /// `turn_ending` or `needs_person` on a run, if any.
    pub async fn stopped_turn(&self, run_id: Uuid) -> Result<Option<Decision>> {
        Ok(sqlx::query_as::<_, Decision>(
            "select id, run_id, kind, answer, probability, marker, used, model, latency_ms, cost_usd, error, created_at
               from decisions
              where run_id = ? and used = 1 and kind in ('turn_ending', 'needs_person')
              order by created_at, rowid limit 1",
        )
        .bind(run_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }
}

#[cfg(test)]
mod tests;
