//! The remedies Hulahoop applied to failed runs by itself. Which remedy a
//! reading gets, and when, is decided in `failures.rs`.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use uuid::Uuid;

/// The longest chain of automatic runs walked back; the bounds keep real
/// chains shorter.
const CHAIN_STEPS: usize = 8;

/// A remedy applied to a failed run, to record.
pub struct NewRemedy<'a> {
    /// The failed run.
    pub run_id: Uuid,
    pub issue_id: Uuid,
    /// The category the failure was read as.
    pub reading: &'a str,
    /// `own` or `model`.
    pub source: &'a str,
    /// The decision the reading came from, when the model's.
    pub decision_id: Option<Uuid>,
    /// `again`, `again_with_memory`, `again_after` or `tell_person`.
    pub remedy: &'a str,
    /// The run started again, when the remedy started one.
    pub next_run_id: Option<Uuid>,
}

/// Reads and writes of remedies. It holds the database.
pub struct RemedyService<'a> {
    db: &'a Db,
}

impl<'a> RemedyService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Record a remedy applied to a failed run.
    pub async fn record(&self, new: NewRemedy<'_>) -> Result<()> {
        sqlx::query(
            "insert into run_remedies (run_id, issue_id, reading, source, decision_id, remedy, next_run_id, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new.run_id)
        .bind(new.issue_id)
        .bind(new.reading)
        .bind(new.source)
        .bind(new.decision_id)
        .bind(new.remedy)
        .bind(new.next_run_id)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The remedies that led to `run_id`, newest first: the remedy that
    /// started it, the one that started the run that failed before it, and so
    /// on. Empty for a run a person or the workflow started.
    pub async fn chain(&self, run_id: Uuid) -> Result<Vec<String>> {
        let mut chain = Vec::new();
        let mut run = run_id;
        while chain.len() < CHAIN_STEPS {
            let found: Option<(Uuid, String)> =
                sqlx::query_as("select run_id, remedy from run_remedies where next_run_id = ?")
                    .bind(run)
                    .fetch_optional(&self.db.pool)
                    .await?;
            let Some((failed, remedy)) = found else {
                break;
            };
            chain.push(remedy);
            run = failed;
        }
        Ok(chain)
    }
}

#[cfg(test)]
mod tests;
