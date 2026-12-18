//! Reviews: a verdict one run gave on another run's work, with what it said.

use crate::db::{now_rfc3339, Db};
use crate::model::Review;
use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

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
        Ok(sqlx::query_as::<_, Review>(
            "select * from reviews where issue_id = ? order by created_at desc",
        )
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The reviews of one run's work, newest first.
    pub async fn of_run(&self, reviewed_run_id: Uuid) -> Result<Vec<Review>> {
        Ok(sqlx::query_as::<_, Review>(
            "select * from reviews where reviewed_run_id = ? order by created_at desc",
        )
        .bind(reviewed_run_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// What the newest review of a run's work said.
    pub async fn latest_body_of_run(&self, reviewed_run_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, String>(
            "select body from reviews where reviewed_run_id = ? order by created_at desc limit 1",
        )
        .bind(reviewed_run_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The review a run wrote, or failing that the newest review of its work.
    /// A turn that follows a reviewer's run reads the review that run wrote;
    /// one that follows a builder's run reads what was said about it.
    pub async fn by_or_of_run(&self, run_id: Uuid) -> Result<Option<Review>> {
        Ok(sqlx::query_as::<_, Review>(
            "select * from reviews where reviewer_run_id = ? or reviewed_run_id = ?
              order by reviewer_run_id = ? desc, created_at desc limit 1",
        )
        .bind(run_id)
        .bind(run_id)
        .bind(run_id)
        .fetch_optional(&self.db.pool)
        .await?)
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
        Ok(sqlx::query_as::<_, Review>(
            "select r.* from reviews r join runs rr on rr.id = r.reviewer_run_id
              where r.issue_id = ? and rr.agent_id = ? and rr.id != ? and r.created_at < ?
              order by r.created_at desc limit 1",
        )
        .bind(issue_id)
        .bind(agent_id)
        .bind(not_run)
        .bind(before)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The newest verdict this agent gave on a run's work.
    pub async fn verdict_by_agent(
        &self,
        reviewed_run_id: Uuid,
        agent_id: Uuid,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, String>(
            "select reviews.verdict from reviews join runs on runs.id = reviews.reviewer_run_id
              where reviews.reviewed_run_id = ? and runs.agent_id = ?
              order by reviews.created_at desc limit 1",
        )
        .bind(reviewed_run_id)
        .bind(agent_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether a run's work has been judged: by `agent_id` when one is given,
    /// by anyone when it is `None`.
    pub async fn judged(&self, reviewed_run_id: Uuid, agent_id: Option<Uuid>) -> Result<bool> {
        let reviewed: Option<(Uuid,)> = sqlx::query_as(
            "select reviews.id from reviews join runs on runs.id = reviews.reviewer_run_id
              where reviews.reviewed_run_id = ? and (? is null or runs.agent_id = ?) limit 1",
        )
        .bind(reviewed_run_id)
        .bind(agent_id)
        .bind(agent_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(reviewed.is_some())
    }

    /// The newest verdict on a run's work and who gave it.
    pub async fn newest_judgement(&self, reviewed_run_id: Uuid) -> Result<Option<Judgement>> {
        let row: Option<(String, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "select reviews.verdict, reviews.reviewer_run_id, runs.agent_id
               from reviews left join runs on runs.id = reviews.reviewer_run_id
              where reviews.reviewed_run_id = ?
              order by reviews.created_at desc limit 1",
        )
        .bind(reviewed_run_id)
        .fetch_optional(&self.db.pool)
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
        sqlx::query(
            "insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at)
             values (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(new.issue_id)
        .bind(new.reviewed_run_id)
        .bind(new.reviewer_run_id)
        .bind(new.verdict)
        .bind(new.body)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
