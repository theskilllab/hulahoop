//! The Ready marker: a person's judgement that a task in Backlog is described
//! well enough to work from. The app's toggle and the `mark_task` tool both
//! come here; nothing that starts work reads the marker.

use super::Engine;
use crate::model::Issue;
use crate::services::IssueService;
use anyhow::{bail, Result};
use hulahoop_core::IssueStatus;
use uuid::Uuid;

impl Engine {
    /// Marks a task in Backlog Ready, or with `false`, Unplanned, and returns
    /// it. Marking the state it already has succeeds: two people pressing the
    /// same toggle should not see an error.
    pub async fn set_ready(&self, issue_id: Uuid, ready: bool) -> Result<Issue> {
        let issues = IssueService::new(&self.db);
        let issue = issues.get(issue_id).await?;
        let status = issue.status_enum();
        if status != IssueStatus::Backlog {
            bail!(
                "{} is {}; only a task in Backlog is marked Ready or Unplanned.",
                issue.issue_key,
                status.title()
            );
        }
        issues.set_ready(issue_id, ready).await?;
        issues.get(issue_id).await
    }
}
