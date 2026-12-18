//! Reviews: a verdict one run gave on another run's work, with what it said.

use crate::db::{now_rfc3339, Db};
use crate::model::Review;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::Reviews;
use hulahoop_entity::reviews::{ActiveModel, Column, Model, Relation};
use hulahoop_entity::runs;
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, JoinType, Order, QueryFilter, QueryOrder, QuerySelect,
    QueryTrait, RelationTrait,
};
use uuid::Uuid;

mod rows;

/// The newest verdict on a run, with who gave it.
pub struct Judgement {
    pub verdict: String,
    /// The reviewer's run; `None` when a person gave the verdict.
    pub reviewer_run_id: Option<Uuid>,
    pub reviewer_agent_id: Option<Uuid>,
}

/// A review to record.
pub struct NewReview<'a> {
    pub issue_id: Uuid,
    pub reviewed_run_id: Uuid,
    pub reviewer_run_id: Uuid,
    pub verdict: &'a str,
    pub body: &'a str,
}

/// Every read and write of a review. It holds the database; what it returns
/// is plain data.
pub struct ReviewService<'a> {
    db: &'a Db,
}

impl<'a> ReviewService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// A task's reviews, newest first.
    pub async fn of_issue(&self, issue_id: Uuid) -> Result<Vec<Review>> {
        reviews(
            Reviews::find()
                .filter(Column::IssueId.eq(issue_id))
                .order_by_desc(Column::CreatedAt)
                .all(&self.db.orm)
                .await?,
        )
    }

    /// The reviews of one run's work, newest first.
    pub async fn of_run(&self, reviewed_run_id: Uuid) -> Result<Vec<Review>> {
        reviews(
            Reviews::find()
                .filter(Column::ReviewedRunId.eq(reviewed_run_id))
                .order_by_desc(Column::CreatedAt)
                .all(&self.db.orm)
                .await?,
        )
    }

    /// What the newest review of a run's work said.
    pub async fn latest_body_of_run(&self, reviewed_run_id: Uuid) -> Result<Option<String>> {
        Ok(Reviews::find()
            .select_only()
            .column(Column::Body)
            .filter(Column::ReviewedRunId.eq(reviewed_run_id))
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// The review a run wrote, or failing that the newest review of its work.
    /// A turn that follows a reviewer's run reads the review that run wrote;
    /// one that follows a builder's run reads what was said about it.
    pub async fn by_or_of_run(&self, run_id: Uuid) -> Result<Option<Review>> {
        Reviews::find()
            .filter(
                Condition::any()
                    .add(Column::ReviewerRunId.eq(run_id))
                    .add(Column::ReviewedRunId.eq(run_id)),
            )
            .order_by(Expr::col(Column::ReviewerRunId).eq(run_id), Order::Desc)
            .order_by_desc(Column::CreatedAt)
            .one(&self.db.orm)
            .await?
            .map(Review::try_from)
            .transpose()
    }

    /// The newest review of a task that this agent wrote in an earlier run,
    /// before `before`. Keyed by the agent's identity, so it holds whatever
    /// the agent is called.
    pub async fn previous_by_agent(
        &self,
        issue_id: Uuid,
        agent_id: Uuid,
        not_run: Uuid,
        before: DateTime<Utc>,
    ) -> Result<Option<Review>> {
        // The stored times are text, compared as the text sqlx wrote for a time.
        Reviews::find()
            .join(JoinType::InnerJoin, Relation::Runs2.def())
            .filter(Column::IssueId.eq(issue_id))
            .filter(runs::Column::AgentId.eq(agent_id))
            .filter(runs::Column::Id.ne(not_run))
            .filter(Column::CreatedAt.lt(before.to_rfc3339()))
            .order_by_desc(Column::CreatedAt)
            .one(&self.db.orm)
            .await?
            .map(Review::try_from)
            .transpose()
    }

    /// The newest verdict this agent gave on a run's work.
    pub async fn verdict_by_agent(
        &self,
        reviewed_run_id: Uuid,
        agent_id: Uuid,
    ) -> Result<Option<String>> {
        Ok(Reviews::find()
            .select_only()
            .column(Column::Verdict)
            .join(JoinType::InnerJoin, Relation::Runs2.def())
            .filter(Column::ReviewedRunId.eq(reviewed_run_id))
            .filter(runs::Column::AgentId.eq(agent_id))
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Whether a run's work has been judged: by `agent_id` when one is given,
    /// by anyone when it is `None`.
    pub async fn judged(&self, reviewed_run_id: Uuid, agent_id: Option<Uuid>) -> Result<bool> {
        // The join stays without an agent: a person's verdict has no reviewer
        // run and does not count.
        let reviewed: Option<Uuid> = Reviews::find()
            .select_only()
            .column(Column::Id)
            .join(JoinType::InnerJoin, Relation::Runs2.def())
            .filter(Column::ReviewedRunId.eq(reviewed_run_id))
            .apply_if(agent_id, |select, agent_id| {
                select.filter(runs::Column::AgentId.eq(agent_id))
            })
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(reviewed.is_some())
    }

    /// The newest verdict on a run's work and who gave it.
    pub async fn newest_judgement(&self, reviewed_run_id: Uuid) -> Result<Option<Judgement>> {
        let row: Option<(String, Option<Uuid>, Option<Uuid>)> = Reviews::find()
            .select_only()
            .column(Column::Verdict)
            .column(Column::ReviewerRunId)
            .column(runs::Column::AgentId)
            .join(JoinType::LeftJoin, Relation::Runs2.def())
            .filter(Column::ReviewedRunId.eq(reviewed_run_id))
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(
            row.map(|(verdict, reviewer_run_id, reviewer_agent_id)| Judgement {
                verdict,
                reviewer_run_id,
                reviewer_agent_id,
            }),
        )
    }

    /// Record a review.
    pub async fn record(&self, new: NewReview<'_>) -> Result<()> {
        Reviews::insert(ActiveModel {
            id: Set(Uuid::now_v7()),
            issue_id: Set(new.issue_id),
            reviewed_run_id: Set(new.reviewed_run_id),
            reviewer_run_id: Set(Some(new.reviewer_run_id)),
            verdict: Set(new.verdict.to_owned()),
            body: Set(new.body.to_owned()),
            created_at: Set(now_rfc3339()),
        })
        .exec_without_returning(&self.db.orm)
        .await?;
        Ok(())
    }
}

/// Stored rows turned into reviews, in the order they came.
fn reviews(rows: Vec<Model>) -> Result<Vec<Review>> {
    rows.into_iter().map(Review::try_from).collect()
}

#[cfg(test)]
mod tests;
