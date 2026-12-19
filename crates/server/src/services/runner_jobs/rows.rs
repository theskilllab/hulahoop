//! A stored runner job row turned into what the service hands out.

use crate::model::RunnerJob;
use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::runner_jobs::Model;

impl TryFrom<Model> for RunnerJob {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(RunnerJob {
            claimed_at: optional_time(row.claimed_at, "a runner job's claimed_at")?,
            finished_at: optional_time(row.finished_at, "a runner job's finished_at")?,
            created_at: stored_time(&row.created_at, "a runner job's created_at")?,
            id: row.id,
            repo_id: row.repo_id,
            issue_id: row.issue_id,
            kind: row.kind,
            payload: row.payload,
            status: row.status,
            result: row.result,
            error: row.error,
        })
    }
}

fn optional_time(text: Option<String>, what: &str) -> Result<Option<DateTime<Utc>>> {
    text.map(|text| stored_time(&text, what)).transpose()
}
