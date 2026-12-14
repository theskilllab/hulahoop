//! Closing a task that has a repository but nothing to land: no pull request
//! and no run that published a head. Work a person did by hand (a check, a
//! decision, something done outside Hulahoop) ends this way.

use super::Merged;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::RunService;
use anyhow::{bail, Result};
use hulahoop_core::{AuthorType, IssueStatus};
use uuid::Uuid;

impl Engine {
    /// Closes a task nothing was published on. `merged_at` still dates the
    /// finish, so what waits on the task is released and its cost is
    /// attributed; no revision is recorded and the base does not move. A run
    /// that is queued or running refuses the close: finishing would orphan
    /// work that may still publish.
    pub(super) async fn close_with_nothing_published(
        &self,
        issue: &Issue,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        if let Some(run) = RunService::new(&self.db).live_on(issue.id).await? {
            bail!(
                "{} has a run that is {}. Cancel it or let it finish, then move the task.",
                issue.issue_key,
                run.status
            );
        }
        let closed = self
            .move_to_as(issue.id, IssueStatus::Done, actor, Some(&Merged::now(None)))
            .await?;
        self.comment(
            issue.id,
            AuthorType::Server,
            None,
            "Closed. Nothing was published on this task, so there is nothing to merge.",
            false,
        )
        .await?;
        Ok(closed)
    }
}
