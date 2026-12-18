//! A stored review row turned into what the service hands out.

use crate::model::Review;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::reviews::Model;

impl TryFrom<Model> for Review {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Review {
            created_at: stored_time(&row.created_at, "a review's created_at")?,
            id: row.id,
            issue_id: row.issue_id,
            reviewed_run_id: row.reviewed_run_id,
            reviewer_run_id: row.reviewer_run_id,
            verdict: row.verdict,
            body: row.body,
        })
    }
}
