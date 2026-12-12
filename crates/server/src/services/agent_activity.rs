//! An agent's activity log: a time and a sentence per step of its turns,
//! worded from rows Hulahoop already keeps (runs, the agent's comments and
//! the finished `open_pr` jobs). Nothing is written for it.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// One line of an agent's activity log.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityLine {
    /// `<run id>:start`, `<run id>:end` or `pull:<job id>`.
    pub id: String,
    pub at: DateTime<Utc>,
    /// picked_up, pull_request, finished, asked, failed, timed_out or stopped.
    pub kind: String,
    pub text: String,
    /// True for a failed or timed-out turn's line.
    pub failed: bool,
    pub run_id: Uuid,
    /// The run's status now; the transcript needs it.
    pub run_status: String,
    pub issue_key: String,
}

/// One page of the log, newest first, and whether older lines exist.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityPage {
    pub lines: Vec<ActivityLine>,
    pub more: bool,
}

/// Reads an agent's activity log.
pub struct AgentActivityService<'a> {
    #[allow(dead_code)]
    db: &'a Db,
}

impl<'a> AgentActivityService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The agent's lines older than `before`, newest first, at most `limit`
    /// (clamped to 1..=200). An agent outside `workspace_id` gives nothing.
    pub async fn page(
        &self,
        _workspace_id: Uuid,
        _agent_id: Uuid,
        _before: Option<DateTime<Utc>>,
        _limit: i64,
    ) -> Result<ActivityPage> {
        todo!("AgentActivityService::page is not built yet")
    }
}

#[cfg(test)]
mod tests;
