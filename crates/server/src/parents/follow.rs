//! Writing a parent's derived status. A parent blocked on its own account (an
//! open split, a planning turn's question, a failed planning run, the turn
//! cap) and a parent a person cancelled are left alone: the first waits for
//! its answer, the second was closed on purpose.

use super::derive::{derive, Standing};
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueLinkService, IssueService, SubStanding};
use anyhow::Result;
use chrono::Utc;
use hulahoop_core::{AuthorType, IssueStatus};
use uuid::Uuid;

/// Whether the task is blocked on its own account: it remembers the status
/// it left and has a pinned question or reason. A Blocked derived from the
/// sub-tasks is written with no status to return to, which tells the two
/// apart even when an old pin is still on the task.
pub(crate) fn blocked_on_its_own(issue: &Issue) -> bool {
    on_its_own(
        issue.status_enum(),
        issue.status_before_blocked.is_some(),
        issue.pinned_comment_id.is_some(),
    )
}

fn on_its_own(status: IssueStatus, left_a_status: bool, pinned: bool) -> bool {
    status == IssueStatus::Blocked && left_a_status && pinned
}

/// Whether a task with these facts is Blocked only because its sub-tasks
/// are: blocked, not on its own account, and a parent. The push rule decides
/// from facts it read in one query, so the rule is on facts, not an `Issue`.
pub(crate) fn waits_on_sub_tasks(
    status: IssueStatus,
    left_a_status: bool,
    pinned: bool,
    is_parent: bool,
) -> bool {
    status == IssueStatus::Blocked && !on_its_own(status, left_a_status, pinned) && is_parent
}

impl Engine {
    /// Whether the task is Blocked only because its sub-tasks are: it has
    /// sub-tasks and is not blocked on its own account. Nothing on such a task
    /// can be answered or resumed; its status follows from the sub-tasks.
    pub async fn blocked_by_sub_tasks(&self, issue: &Issue) -> Result<bool> {
        let (left, pinned) = (
            issue.status_before_blocked.is_some(),
            issue.pinned_comment_id.is_some(),
        );
        if !waits_on_sub_tasks(issue.status_enum(), left, pinned, true) {
            return Ok(false);
        }
        self.is_parent(issue.id).await
    }

    /// Derives again the status of the family `issue_id` belongs to: its
    /// parent's, or its own when it is a parent. A failure is logged, never
    /// raised: the change that got here already happened.
    pub(crate) async fn follow_family(&self, issue_id: Uuid) {
        let parent = match self.family_parent(issue_id).await {
            Ok(Some(parent)) => parent,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(issue = %issue_id, %error, "could not read the task's family");
                return;
            }
        };
        if let Err(error) = self.follow_sub_tasks(parent).await {
            tracing::warn!(issue = %parent, %error, "could not derive the parent's status");
        }
    }

    /// Derives the status of every parent, so parents that predate the rule
    /// are right without anyone touching them. Running it twice changes
    /// nothing.
    pub async fn follow_all_parents(&self) -> Result<()> {
        for parent in IssueLinkService::new(&self.db).parents().await? {
            if let Err(error) = self.follow_sub_tasks(parent).await {
                tracing::warn!(issue = %parent, %error, "could not derive the parent's status");
            }
        }
        Ok(())
    }

    /// Derives `parent`'s status from its sub-tasks and stores it.
    pub(crate) async fn follow_sub_tasks(&self, parent: Uuid) -> Result<()> {
        let issue = IssueService::new(&self.db).get(parent).await?;
        if issue.status_enum() == IssueStatus::Cancelled || blocked_on_its_own(&issue) {
            return Ok(());
        }
        let Some(derived) = self.derived_status(parent).await? else {
            return Ok(());
        };
        self.write_derived(&issue, derived).await
    }

    /// The status `parent`'s sub-tasks give it, written nowhere; `None` when
    /// no sub-task counts and the parent stays where it is.
    pub(crate) async fn derived_status(&self, parent: Uuid) -> Result<Option<IssueStatus>> {
        let standings = IssueLinkService::new(&self.db)
            .sub_task_standings(parent)
            .await?;
        Ok(derive(&rule_input(&standings)))
    }

    async fn family_parent(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        let links = IssueLinkService::new(&self.db);
        if let Some(parent) = links.parent_of(issue_id).await? {
            return Ok(Some(parent));
        }
        Ok(links.has_sub_tasks(issue_id).await?.then_some(issue_id))
    }

    /// Done goes through `move_to`, as a merge does, so what comes after the
    /// parent is released. Any other status is a plain write: no turns, no
    /// run and no pull request belong to a parent.
    async fn write_derived(&self, parent: &Issue, to: IssueStatus) -> Result<()> {
        let from = parent.status_enum();
        // A Blocked that still remembers a status is the parent's own block
        // without its pin, and is rewritten as a derived one.
        let remembers = to == IssueStatus::Blocked && parent.status_before_blocked.is_some();
        if from == to && !remembers {
            return Ok(());
        }
        let issues = IssueService::new(&self.db);
        let now = Utc::now().to_rfc3339();
        if to == IssueStatus::Done {
            issues.set_merged(parent.id, None, &now).await?;
            self.comment(
                parent.id,
                AuthorType::Server,
                None,
                "Done: every sub-task has merged or was cancelled.",
                false,
            )
            .await?;
            Box::pin(self.move_to(parent.id, IssueStatus::Done)).await?;
            return Ok(());
        }
        if from == IssueStatus::Done {
            issues.clear_merged(parent.id).await?;
        }
        issues
            .set_status(parent.id, to.as_str(), None, &now)
            .await?;
        if from != to {
            issues
                .record_status_change(parent.id, from.as_str(), to.as_str(), None)
                .await?;
        }
        Ok(())
    }
}

/// The standings the rule reads. A status the server does not know is left
/// out rather than guessed.
fn rule_input(standings: &[SubStanding]) -> Vec<Standing> {
    standings
        .iter()
        .filter_map(|sub| {
            IssueStatus::parse(&sub.status).map(|status| Standing {
                status,
                worked: sub.worked,
            })
        })
        .collect()
}
