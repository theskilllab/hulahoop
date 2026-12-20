//! A stored run reading row turned into what the service hands out.

use super::RunReading;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::run_readings::Model;

impl TryFrom<Model> for RunReading {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(RunReading {
            created_at: stored_time(&row.created_at, "a run reading's created_at")?,
            run_id: row.run_id,
            cause: row.cause,
            quote: row.quote,
            quote_from: row.quote_from,
            action: row.action,
            model: row.model,
            probability: row.probability,
        })
    }
}
