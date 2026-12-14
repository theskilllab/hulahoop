//! The base line and tags a fetch reports, recorded for working out a
//! repository's releases. An older runner reports none, and then nothing
//! changes.

use super::Engine;
use crate::services::releases::{RecordedTag, ReleaseHistoryService};
use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use uuid::Uuid;

/// The `history` part of a fetch job's result.
#[derive(Deserialize)]
struct History {
    from: i64,
    #[serde(default)]
    commits: Vec<String>,
    #[serde(default)]
    tags: Vec<HistoryTag>,
}

#[derive(Deserialize)]
struct HistoryTag {
    name: String,
    revision: String,
    #[serde(default)]
    tagged_at: Option<String>,
}

impl Engine {
    /// Store the history a fetch reported. A malformed one is logged and
    /// skipped: the fetch itself succeeded, and the next one reports again.
    pub(super) async fn record_history(&self, repo_id: Uuid, payload: &Value) -> Result<()> {
        let Some(raw) = payload.get("history").filter(|h| !h.is_null()) else {
            return Ok(());
        };
        let history = match History::deserialize(raw) {
            Ok(history) => history,
            Err(error) => {
                tracing::warn!(repo = %repo_id, "the fetch reported an unreadable history: {error}");
                return Ok(());
            }
        };
        let tags: Vec<RecordedTag> = history
            .tags
            .into_iter()
            .map(|tag| RecordedTag {
                name: tag.name,
                revision: tag.revision,
                tagged_at: tag.tagged_at,
            })
            .collect();
        ReleaseHistoryService::new(&self.db)
            .record(repo_id, history.from, &history.commits, &tags)
            .await
            .map_err(|error| anyhow!("recording the fetched history: {error:#}"))
    }
}

/// A job result as it is stored on the job: a fetch's line of commits is
/// left out, since a first fetch reports the whole line and it is already
/// recorded in its own table. How many there were is kept.
pub(super) fn stored_result<'p>(kind: &str, payload: &'p Value) -> Cow<'p, Value> {
    let Some(commits) = payload
        .pointer("/history/commits")
        .and_then(Value::as_array)
        .filter(|_| kind == "fetch")
    else {
        return Cow::Borrowed(payload);
    };
    let mut stored = payload.clone();
    stored["history"]["commit_count"] = json!(commits.len());
    if let Some(history) = stored["history"].as_object_mut() {
        history.remove("commits");
    }
    Cow::Owned(stored)
}
