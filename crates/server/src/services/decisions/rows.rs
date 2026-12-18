//! A stored decision row turned into what the service hands out.

use super::Decision;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::decisions::Model;

impl TryFrom<Model> for Decision {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Decision {
            created_at: stored_time(&row.created_at, "a decision's created_at")?,
            id: row.id,
            run_id: row.run_id,
            kind: row.kind,
            answer: row.answer,
            probability: row.probability,
            marker: row.marker,
            used: row.used != 0,
            model: row.model,
            latency_ms: row.latency_ms,
            cost_usd: row.cost_usd,
            error: row.error,
        })
    }
}
