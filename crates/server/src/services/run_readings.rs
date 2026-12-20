//! Run readings: the decision model's reading of why a run handed to a
//! person failed. Making one is `stuck`'s; this service only keeps and
//! returns them. Nothing in the engine reads them to decide anything.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{Comments, Issues, RunReadings};
use hulahoop_entity::run_readings::{ActiveModel, Column};
use hulahoop_entity::{comments, issues};
use sea_orm::sea_query::OnConflict;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, JoinType, QueryFilter, QuerySelect};
use uuid::Uuid;

mod rows;

/// One run's reading, as stored. The sentences shown to a person are not
/// stored; they are worded from `cause` and `action` when read.
#[derive(Debug, Clone, PartialEq)]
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
        let row = ActiveModel {
            run_id: Set(new.run_id),
            cause: Set(new.cause.to_string()),
            quote: Set(new.quote.to_string()),
            quote_from: Set(new.quote_from.to_string()),
            action: Set(new.action.map(str::to_string)),
            model: Set(new.model.to_string()),
            probability: Set(new.probability),
            created_at: Set(now_rfc3339()),
        };
        RunReadings::insert(row)
            .on_conflict(OnConflict::column(Column::RunId).do_nothing().to_owned())
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// A run's reading, or `None` when it has none.
    pub async fn of_run(&self, run_id: Uuid) -> Result<Option<RunReading>> {
        RunReadings::find_by_id(run_id)
            .one(&self.db.orm)
            .await?
            .map(RunReading::try_from)
            .transpose()
    }

    /// The reading of the failed run whose note is pinned on a blocked task.
    /// `None` once the task is not blocked, or another note took the pin.
    pub async fn of_blocked_issue(&self, issue_id: Uuid) -> Result<Option<RunReading>> {
        // No foreign key from comments.run_id to run_readings, so the schema
        // gives no relation.
        let note = RunReadings::belongs_to(Comments)
            .from(Column::RunId)
            .to(comments::Column::RunId);
        // The schema's issues-to-comments relation is the Lumi question, not
        // the pin.
        let task = Comments::belongs_to(Issues)
            .from(comments::Column::Id)
            .to(issues::Column::PinnedCommentId);
        RunReadings::find()
            .join(JoinType::InnerJoin, note.into())
            .join(JoinType::InnerJoin, task.into())
            .filter(issues::Column::Id.eq(issue_id))
            .filter(issues::Column::Status.eq("blocked"))
            .one(&self.db.orm)
            .await?
            .map(RunReading::try_from)
            .transpose()
    }
}

#[cfg(test)]
mod tests;
