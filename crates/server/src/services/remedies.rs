//! The remedies Hulahoop applied to failed runs by itself. Which remedy a
//! reading gets, and when, is decided in `failures.rs`.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use hulahoop_entity::prelude::RunRemedies;
use hulahoop_entity::run_remedies::{ActiveModel, Column};
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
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
        let row = ActiveModel {
            run_id: Set(new.run_id),
            issue_id: Set(new.issue_id),
            reading: Set(new.reading.to_string()),
            source: Set(new.source.to_string()),
            decision_id: Set(new.decision_id),
            remedy: Set(new.remedy.to_string()),
            next_run_id: Set(new.next_run_id),
            created_at: Set(now_rfc3339()),
        };
        RunRemedies::insert(row)
            .exec_without_returning(&self.db.orm)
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
            let found = RunRemedies::find()
                .select_only()
                .column(Column::RunId)
                .column(Column::Remedy)
                .filter(Column::NextRunId.eq(run))
                .into_tuple::<(Uuid, String)>()
                .one(&self.db.orm)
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
