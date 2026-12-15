//! What the links between tasks make the server do: which task may start,
//! and what a task that finished releases.
//!
//! A task is held, at every turn the server starts, while a task it comes
//! `after` has not finished, or while an unfinished sibling that may work in
//! its repository comes first (`held_by_sibling` says when). Having run does
//! not free a task: only a person's Start does, and the task remembers it
//! (`issues.let_through_at`), so its later turns follow. The server's starts
//! and Lumi's never pass a hold. A held task keeps its status and its work,
//! and its next turn starts when what held it finishes. A parent never runs:
//! its status follows from its sub-tasks (`parents.rs`). Nothing tells a
//! person what a task waits for; the log does.

use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueLinkService, IssueService};
use anyhow::{bail, Result};
use hulahoop_core::{AuthorType, IssueEvent, IssueStatus};
use uuid::Uuid;

/// Who asks for a run, which decides whether a hold applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// A person's Start: it passes a hold and lets the task through for good.
    Person,
    /// The server's dispatch or Lumi: held tasks stay where they are.
    Server,
    /// A person sent a parent back to planning (`plan_again`): the one run a
    /// parent may have. Only `plan_again` passes it.
    PlanAgain,
    /// The server runs a failed turn again: the turn had started, so no hold
    /// is asked and nothing is remembered.
    Again,
}

impl Engine {
    /// Whether the task has sub-tasks, which makes it a parent.
    pub(crate) async fn is_parent(&self, issue_id: Uuid) -> Result<bool> {
        IssueLinkService::new(&self.db)
            .has_sub_tasks(issue_id)
            .await
    }

    /// The key of a task that holds this one back; `None` when it is free.
    /// A task a person let through is never held, so a person's Start is
    /// needed once and its later turns follow.
    pub(crate) async fn held_by(&self, issue: &Issue) -> Result<Option<String>> {
        let links = IssueLinkService::new(&self.db);
        if links.let_through(issue.id).await? {
            return Ok(None);
        }
        if let Some(key) = links.held_by_after(issue.id).await? {
            return Ok(Some(key));
        }
        links.held_by_sibling(issue.id).await
    }

    /// Refuses a run on a parent, unless a person sent it back to planning,
    /// and on a held task when the server asks.
    pub(crate) async fn check_may_start(&self, issue: &Issue, asked: Asked) -> Result<()> {
        if asked == Asked::PlanAgain {
            return Ok(());
        }
        if self.is_parent(issue.id).await? {
            bail!(
                "{} has sub-tasks, so no run starts on it. Start one of its sub-tasks.",
                issue.issue_key
            );
        }
        if asked != Asked::Server {
            return Ok(());
        }
        if let Some(other) = self.held_by(issue).await? {
            bail!(
                "{} waits for {other} to merge. A person can start it anyway.",
                issue.issue_key
            );
        }
        Ok(())
    }

    /// What follows a task that just became Done or Cancelled: a cancelled
    /// parent takes its unstarted sub-tasks with it, and what waited on the
    /// task is started. Each failure is logged; the move that got here
    /// already happened.
    pub(crate) async fn after_finish(&self, issue: &Issue, from: IssueStatus) {
        if from.is_terminal() || !issue.status_enum().is_terminal() {
            return;
        }
        if issue.status_enum() == IssueStatus::Cancelled {
            if let Err(error) = self.cancel_unstarted_sub_tasks(issue).await {
                tracing::warn!(issue = %issue.id, %error, "could not cancel the sub-tasks");
            }
        }
        match IssueLinkService::new(&self.db).released_by(issue.id).await {
            Ok(released) => self.start_if_free(&released).await,
            Err(error) => {
                tracing::warn!(issue = %issue.id, %error, "could not read what the task held")
            }
        }
    }

    /// Dispatches each task, as a move into its status would. A held task
    /// stays silent; any other refusal is said on the task.
    pub(crate) async fn start_if_free(&self, ids: &[Uuid]) {
        for id in ids {
            let task = match IssueService::new(&self.db).get(*id).await {
                Ok(task) => task,
                Err(error) => {
                    tracing::warn!(issue = %id, %error, "could not read a released task");
                    continue;
                }
            };
            if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&task)).await {
                let _ = self
                    .comment(
                        task.id,
                        AuthorType::Server,
                        None,
                        &format!("the workflow wants an agent here, but none could start: {error}"),
                        false,
                    )
                    .await;
            }
        }
    }

    async fn cancel_unstarted_sub_tasks(&self, parent: &Issue) -> Result<()> {
        let links = IssueLinkService::new(&self.db);
        for sub in links.unstarted_sub_tasks(parent.id).await? {
            let key = &parent.issue_key;
            IssueService::new(&self.db)
                .set_abandon_reason(sub, &format!("its parent {key} was cancelled"))
                .await?;
            self.comment(
                sub,
                AuthorType::Server,
                None,
                &format!("Cancelled with its parent {key}."),
                false,
            )
            .await?;
            Box::pin(self.transition(sub, IssueEvent::Abandon)).await?;
        }
        Ok(())
    }
}
