//! A person rejects a proposed split with a button or a tool: the reason, or
//! a sentence saying there was none, is the answer the planner reads. It is
//! never read for meaning.

use super::answer::NO_REASON;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueService, SplitProposalService};
use anyhow::{bail, Result};
use uuid::Uuid;

impl Engine {
    /// Rejects the split proposed for `issue_id` and resumes the task, so the
    /// next planning turn reads why.
    pub async fn reject_split(
        &self,
        issue_id: Uuid,
        reason: Option<&str>,
        by: Uuid,
    ) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let splits = SplitProposalService::new(&self.db);
        let Some(open) = splits.open_of(issue.id).await? else {
            bail!("no split is proposed for {}", issue.issue_key);
        };
        if self.split_waited_on(&issue).await?.is_none() {
            splits
                .decide(open.id, "dismissed", Some(by), Some("the task moved on"))
                .await?;
            bail!(
                "{} has moved on since this split was proposed; plan it again",
                issue.issue_key
            );
        }
        let reason = reason
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .unwrap_or(NO_REASON);
        self.resume_answered(issue_id, reason, Some(by)).await
    }
}
