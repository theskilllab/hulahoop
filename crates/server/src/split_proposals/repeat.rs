//! A split a person rejected is not proposed again unchanged: on HUL-150 the
//! same proposal came back twice within minutes. The planner is warned when
//! it records one, and one that is identical is turned into a question.

use super::{Entry, Proposed};
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::SplitProposalService;
use anyhow::Result;
use hulahoop_core::{AuthorType, IssueEvent};
use uuid::Uuid;

/// `text` with its runs of whitespace made one space.
fn folded(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The same sub-tasks: titles alike but for case and spacing, the same
/// repositories and the same links, position by position.
pub(super) fn same_sub_tasks(one: &[Entry], other: &[Entry]) -> bool {
    one.len() == other.len()
        && one.iter().zip(other).all(|(one, other)| {
            folded(&one.title).to_lowercase() == folded(&other.title).to_lowercase()
                && one.repo_id == other.repo_id
                && one.after == other.after
        })
}

/// The same sub-tasks with the same plans, spacing aside.
pub(super) fn same_split(one: &[Entry], other: &[Entry]) -> bool {
    same_sub_tasks(one, other)
        && one
            .iter()
            .zip(other)
            .all(|(one, other)| folded(&one.plan) == folded(&other.plan))
}

/// The task's newest proposal, when a person rejected it.
struct Rejected {
    reason: String,
    entries: Vec<Entry>,
}

impl Engine {
    async fn rejected_last(&self, issue_id: Uuid) -> Result<Option<Rejected>> {
        let newest = SplitProposalService::new(&self.db)
            .newest_of(issue_id)
            .await?;
        let Some(newest) = newest.filter(|newest| newest.rejected_at.is_some()) else {
            return Ok(None);
        };
        Ok(Some(Rejected {
            reason: newest.dismiss_reason.unwrap_or_default(),
            entries: serde_json::from_str(&newest.entries)?,
        }))
    }

    /// What `propose_split` tells the planner when it records the sub-tasks
    /// a person just rejected.
    pub(super) async fn repeat_warning(
        &self,
        issue_id: Uuid,
        entries: &[Entry],
    ) -> Result<Option<String>> {
        let Some(rejected) = self.rejected_last(issue_id).await? else {
            return Ok(None);
        };
        if !same_sub_tasks(&rejected.entries, entries) {
            return Ok(None);
        }
        Ok(Some(format!(
            "A person rejected these same sub-tasks (\"{}\"). Propose them again only if the plans now meet that reason; otherwise plan the task as one, or ask what should be different.",
            rejected.reason
        )))
    }

    /// Instead of filing the split a person just rejected, the turn's agent
    /// asks what should be different, and the task waits on that. Whether
    /// it asked.
    pub(super) async fn ask_instead_of_repeating(
        &self,
        issue: &Issue,
        run: &Run,
        proposed: &Proposed,
    ) -> Result<bool> {
        let Some(rejected) = self.rejected_last(issue.id).await? else {
            return Ok(false);
        };
        if !same_split(&rejected.entries, &proposed.entries) {
            return Ok(false);
        }
        let question = format!(
            "This is the same split that was rejected (\"{}\"). What should be different? Say what to change, or that the task should stay one task.",
            rejected.reason
        );
        self.comment_on_run(
            issue.id,
            AuthorType::Agent,
            Some(&run.agent_id.to_string()),
            &question,
            true,
            Some(run.id),
        )
        .await?;
        self.transition(issue.id, IssueEvent::Blocked).await?;
        Ok(true)
    }
}
