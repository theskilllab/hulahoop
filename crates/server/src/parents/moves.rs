//! A person's move of a parent. Its own status follows from its sub-tasks,
//! so a move to To do queues the sub-tasks in Backlog, a move to Backlog
//! returns the ones that have not started, and every other move is refused.
//! The workflow document's moves do not apply to a parent that is not
//! finished: these two are its moves, whatever status it shows.

use super::follow::blocked_on_its_own;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueLinkService, IssueService, RunService, SubStanding};
use anyhow::{bail, Result};
use hulahoop_core::{IssueEvent, IssueStatus};
use uuid::Uuid;

/// What moving a parent did.
pub struct ParentMove {
    /// The parent, with the status its sub-tasks now give it.
    pub parent: Issue,
    /// The sub-tasks that moved, in order.
    pub moved: Vec<Issue>,
    /// Said to the person when the parent did not reach the status asked for.
    pub note: Option<String>,
}

impl Engine {
    /// Whether a person's move of `issue` is a parent move: it has sub-tasks
    /// and has not finished. A finished parent moves as the document says.
    pub async fn moves_as_parent(&self, issue: &Issue) -> Result<bool> {
        if issue.status_enum().is_terminal() {
            return Ok(false);
        }
        self.is_parent(issue.id).await
    }

    /// Moves `parent`'s sub-tasks toward `target` (To do or Backlog), then
    /// derives the parent's status from them.
    pub async fn move_parent_as(
        &self,
        parent: &Issue,
        target: IssueStatus,
        actor: Option<Uuid>,
    ) -> Result<ParentMove> {
        let key = &parent.issue_key;
        if blocked_on_its_own(parent) {
            bail!("{key} waits for an answer. Answer it, or accept or reject its split, first.");
        }
        let standings = IssueLinkService::new(&self.db)
            .sub_task_standings(parent.id)
            .await?;
        let moved = match target {
            IssueStatus::Todo => self.queue_sub_tasks(parent, &standings, actor).await?,
            IssueStatus::Backlog => self.return_sub_tasks(parent, &standings, actor).await?,
            other => bail!(not_by_hand(parent, other)),
        };
        self.follow_sub_tasks(parent.id).await?;
        let parent = IssueService::new(&self.db).get(parent.id).await?;
        let shown = parent.status_enum();
        let note = (shown != target).then(|| {
            format!(
                "{key} stays {}: its sub-tasks that have started were left where they are.",
                shown.title()
            )
        });
        Ok(ParentMove {
            parent,
            moved,
            note,
        })
    }

    /// The moves `move_parent_as` would accept for `parent` now. It may hold
    /// the status the parent already shows.
    pub async fn parent_moves(&self, parent: &Issue) -> Result<Vec<IssueStatus>> {
        if parent.status_enum().is_terminal() || blocked_on_its_own(parent) {
            return Ok(Vec::new());
        }
        let standings = IssueLinkService::new(&self.db)
            .sub_task_standings(parent.id)
            .await?;
        let mut moves = Vec::new();
        if !in_backlog(&standings).is_empty() {
            moves.push(IssueStatus::Todo);
        }
        if !returnable(&standings).is_empty() {
            moves.push(IssueStatus::Backlog);
        }
        Ok(moves)
    }

    /// The panel's "Move to To do" and its way back: a parent moves its
    /// sub-tasks, any other task moves itself.
    pub async fn plan_as(
        &self,
        issue_id: Uuid,
        planned: bool,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let (target, event) = if planned {
            (IssueStatus::Todo, IssueEvent::Plan)
        } else {
            (IssueStatus::Backlog, IssueEvent::Unplan)
        };
        if self.moves_as_parent(&issue).await? {
            return Ok(self.move_parent_as(&issue, target, actor).await?.parent);
        }
        self.transition_as(issue_id, event, actor).await
    }

    /// Reopens a finished task. A parent is Done because its sub-tasks are,
    /// so it is reopened through one of them.
    pub async fn reopen_as(&self, issue_id: Uuid, actor: Option<Uuid>) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if issue.status_enum() == IssueStatus::Done && self.is_parent(issue.id).await? {
            bail!(
                "{} is Done because its sub-tasks are. Reopen a sub-task instead.",
                issue.issue_key
            );
        }
        self.transition_as(issue_id, IssueEvent::Reopen, actor)
            .await
    }

    /// Every sub-task in Backlog goes to To do, in order. The holds between
    /// siblings still start them one after another.
    async fn queue_sub_tasks(
        &self,
        parent: &Issue,
        standings: &[SubStanding],
        actor: Option<Uuid>,
    ) -> Result<Vec<Issue>> {
        let subs = in_backlog(standings);
        if subs.is_empty() {
            bail!(
                "{} has no sub-task in Backlog to move to To do.",
                parent.issue_key
            );
        }
        let mut moved = Vec::with_capacity(subs.len());
        for sub in subs {
            moved.push(self.transition_as(sub, IssueEvent::Plan, actor).await?);
        }
        Ok(moved)
    }

    /// Every sub-task queued in To do and not started returns to Backlog, its
    /// queued run cancelled. One that started stays where it is.
    async fn return_sub_tasks(
        &self,
        parent: &Issue,
        standings: &[SubStanding],
        actor: Option<Uuid>,
    ) -> Result<Vec<Issue>> {
        let subs = returnable(standings);
        if subs.is_empty() {
            bail!(
                "{} has no sub-task that can return to Backlog: every one has started or is already there.",
                parent.issue_key
            );
        }
        let mut moved = Vec::with_capacity(subs.len());
        for sub in subs {
            if let Some(run) = RunService::new(&self.db).live_on(sub).await? {
                self.cancel_run(run.id).await?;
            }
            moved.push(self.transition_as(sub, IssueEvent::Unplan, actor).await?);
        }
        Ok(moved)
    }
}

/// Why a person cannot move an unfinished parent to `target` themselves.
pub(crate) fn not_by_hand(parent: &Issue, target: IssueStatus) -> String {
    format!(
        "{} has sub-tasks, so its status follows from them and it cannot be moved to {} by hand. Move it to To do or Backlog, or move one of its sub-tasks.",
        parent.issue_key,
        target.title()
    )
}

/// The sub-tasks a move to To do queues.
fn in_backlog(standings: &[SubStanding]) -> Vec<Uuid> {
    standings
        .iter()
        .filter(|sub| sub.status == IssueStatus::Backlog.as_str())
        .map(|sub| sub.id)
        .collect()
}

/// The sub-tasks a move to Backlog returns: queued, and no runner took them.
fn returnable(standings: &[SubStanding]) -> Vec<Uuid> {
    standings
        .iter()
        .filter(|sub| sub.status == IssueStatus::Todo.as_str() && !sub.worked)
        .map(|sub| sub.id)
        .collect()
}
