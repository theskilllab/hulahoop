//! Abandoning a task: closing what will not be done, with the reason kept.

use super::Engine;
use crate::model::Issue;
use crate::services::IssueService;
use anyhow::Result;
use hulahoop_core::{AuthorType, IssueEvent};
use uuid::Uuid;

impl Engine {
    /// Cancels a task on behalf of `actor`: keeps the reason, says it in a
    /// comment from the person, then moves the task. The app's Abandon button
    /// and the `abandon_task` tool both come here.
    pub async fn abandon_issue_as(
        &self,
        issue_id: Uuid,
        reason: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        IssueService::new(&self.db)
            .set_abandon_reason(issue_id, reason)
            .await?;
        self.comment(
            issue_id,
            AuthorType::Human,
            actor.map(|id| id.to_string()).as_deref(),
            &format!("Abandoned: {reason}"),
            false,
        )
        .await?;
        self.transition_as(issue_id, IssueEvent::Abandon, actor)
            .await
    }
}
