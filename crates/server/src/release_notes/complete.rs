//! A writer job's end: its answer becomes the writing's text, or the
//! writing fails with the reason. No Lumi message and no comment is written.

use super::clean::without_numbers;
use crate::engine::Engine;
use crate::services::release_writings::ReleaseWritingService;
use anyhow::Result;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

/// The longest answer kept, in characters.
const MOST_CHARS: usize = 20_000;

impl Engine {
    /// Store what the writer job `job` answered, through the job's own
    /// transaction.
    pub(crate) async fn release_notes_complete(
        &self,
        job: Uuid,
        payload: &Value,
        result: &Value,
        error: Option<&str>,
        tx: &mut Transaction<'_, Sqlite>,
    ) -> Result<()> {
        if let Some(error) = error {
            return ReleaseWritingService::fail_in(tx, job, error).await;
        }
        let reply = result["reply"].as_str().unwrap_or_default().trim();
        if reply.is_empty() {
            return ReleaseWritingService::fail_in(tx, job, "the writer answered with nothing")
                .await;
        }
        if reply.chars().count() > MOST_CHARS {
            return ReleaseWritingService::fail_in(tx, job, "the writer's answer was too long")
                .await;
        }
        let prefixes: Vec<String> = payload["release_notes"]["prefixes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|prefix| prefix.as_str().map(str::to_string))
            .collect();
        ReleaseWritingService::finish_in(tx, job, &without_numbers(reply, &prefixes)).await
    }
}
