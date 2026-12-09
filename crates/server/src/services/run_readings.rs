//! Run readings: the decision model's reading of why a run handed to a
//! person failed. Making one is `stuck`'s; this service only keeps and
//! returns them. Nothing in the engine reads them to decide anything.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::FromRow;
use uuid::Uuid;

/// One run's reading, as stored. The sentences shown to a person are not
/// stored; they are worded from `cause` and `action` when read.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct RunReading {
    pub run_id: Uuid,
    /// A `stuck_cause` answer key.
    pub cause: String,
    /// The chosen line, redacted, as it was sent.
    pub quote: String,
    /// `error`, `setup_log` or `output`.
    pub quote_from: String,
    /// A `stuck_action` answer key, when the model was sure of one.
    pub action: Option<String>,
    pub model: String,
    /// The lower of the cause's and the line's probabilities.
    pub probability: f64,
    pub created_at: DateTime<Utc>,
}

/// A reading to store.
pub struct NewRunReading<'a> {
    pub run_id: Uuid,
    pub cause: &'a str,
    pub quote: &'a str,
    pub quote_from: &'a str,
    pub action: Option<&'a str>,
    pub model: &'a str,
    pub probability: f64,
}

/// Every read and write of a run reading. It holds the database; what it
/// returns is plain data.
pub struct RunReadingService<'a> {
    db: &'a Db,
}

impl<'a> RunReadingService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Store a run's reading. A run is read once, so a second reading of the
    /// same run is dropped and the first one stands.
    pub async fn record(&self, new: NewRunReading<'_>) -> Result<()> {
        sqlx::query(
            "insert into run_readings (run_id, cause, quote, quote_from, action, model, probability, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?)
             on conflict(run_id) do nothing",
        )
        .bind(new.run_id)
        .bind(new.cause)
        .bind(new.quote)
        .bind(new.quote_from)
        .bind(new.action)
        .bind(new.model)
        .bind(new.probability)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// A run's reading, or `None` when it has none.
    pub async fn of_run(&self, run_id: Uuid) -> Result<Option<RunReading>> {
        Ok(
            sqlx::query_as::<_, RunReading>("select * from run_readings where run_id = ?")
                .bind(run_id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// The reading of the failed run whose note is pinned on a blocked task.
    /// `None` once the task is not blocked, or another note took the pin.
    pub async fn of_blocked_issue(&self, issue_id: Uuid) -> Result<Option<RunReading>> {
        Ok(sqlx::query_as::<_, RunReading>(
            "select r.* from issues i
               join comments c on c.id = i.pinned_comment_id
               join run_readings r on r.run_id = c.run_id
              where i.id = ? and i.status = 'blocked'",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }
}

#[cfg(test)]
mod tests;
