//! Sub-tasks and `after` links, as a person makes them.
//!
//! A task is `part_of` at most one parent, in a position among that parent's
//! sub-tasks, and the split is one level deep: a sub-task has no sub-tasks.
//! `after` links join any two tasks of one workspace and never form a circle.
//! Each rule is checked here before one service call writes; only "one
//! parent" is also held by the database.

use crate::db;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueLinkService, IssueService, RunService};
use crate::tasks::NewIssue;
use anyhow::{bail, Result};
use std::collections::HashSet;
use uuid::Uuid;

/// A task made a sub-task, with the parent it was taken from.
pub struct Linked {
    pub issue: Issue,
    /// The parent it had before; `None` when it had none or had this one.
    pub moved_from: Option<Issue>,
}

/// A task taken out of its parent.
pub struct Detached {
    pub issue: Issue,
    pub was_part_of: Issue,
}

impl Engine {
    /// Files a sub-task of `parent` from a title. It takes the parent's
    /// project, priority and milestone and goes last in the order.
    pub async fn create_sub_task(&self, parent: Uuid, title: &str) -> Result<Issue> {
        let title = title.trim();
        if title.is_empty() {
            bail!("a task needs a title");
        }
        let parent = IssueService::new(&self.db).get(parent).await?;
        self.check_can_have_sub_tasks(&parent).await?;
        let issue = self
            .create_issue(NewIssue {
                workspace_id: Some(parent.workspace_id),
                project_id: parent.project_id,
                milestone_id: parent.milestone_id,
                priority: Some(parent.priority.clone()),
                title: title.to_string(),
                ..NewIssue::default()
            })
            .await?;
        IssueLinkService::new(&self.db)
            .place_under(issue.id, parent.id, &db::now_rfc3339())
            .await?;
        self.follow_sub_tasks(parent.id).await?;
        Ok(issue)
    }

    /// Makes `child` the last sub-task of `parent`, moving it from the parent
    /// it had.
    pub async fn link_sub_task(&self, child: Uuid, parent: Uuid) -> Result<Linked> {
        if child == parent {
            bail!("a task cannot be part of itself");
        }
        let issues = IssueService::new(&self.db);
        let (issue, parent) = (issues.get(child).await?, issues.get(parent).await?);
        same_workspace(&issue, &parent)?;
        self.check_can_have_sub_tasks(&parent).await?;
        if IssueLinkService::new(&self.db)
            .has_sub_tasks(issue.id)
            .await?
        {
            bail!(
                "{} has sub-tasks; a task with sub-tasks cannot become a sub-task",
                issue.issue_key
            );
        }
        let old = IssueLinkService::new(&self.db)
            .place_under(issue.id, parent.id, &db::now_rfc3339())
            .await?;
        let moved_from = match old {
            Some(id) => Some(issues.get(id).await?),
            None => None,
        };
        self.start_sub_tasks_if_free(parent.id).await?;
        self.follow_sub_tasks(parent.id).await?;
        if let Some(old) = &moved_from {
            self.follow_sub_tasks(old.id).await?;
        }
        Ok(Linked { issue, moved_from })
    }

    /// Takes a sub-task out of its parent.
    pub async fn detach_sub_task(&self, child: Uuid) -> Result<Detached> {
        let issues = IssueService::new(&self.db);
        let issue = issues.get(child).await?;
        let Some(parent) = IssueLinkService::new(&self.db).detach(child).await? else {
            bail!("{} is not a sub-task", issue.issue_key);
        };
        self.start_if_free(&[issue.id]).await;
        self.start_sub_tasks_if_free(parent).await?;
        self.follow_sub_tasks(parent).await?;
        Ok(Detached {
            issue,
            was_part_of: issues.get(parent).await?,
        })
    }

    /// Puts `parent`'s sub-tasks in `order`, which names each exactly once.
    pub async fn reorder_sub_tasks(&self, parent: Uuid, order: &[Uuid]) -> Result<Issue> {
        let parent = IssueService::new(&self.db).get(parent).await?;
        let links = IssueLinkService::new(&self.db);
        let current: HashSet<Uuid> = links.sub_task_ids(parent.id).await?.into_iter().collect();
        let given: HashSet<Uuid> = order.iter().copied().collect();
        if given.len() != order.len() || given != current {
            bail!(
                "the order must name each sub-task of {} exactly once",
                parent.issue_key
            );
        }
        links.set_order(parent.id, order).await?;
        self.start_sub_tasks_if_free(parent.id).await?;
        Ok(parent)
    }

    /// `issue` comes after `after`. Adding a link that is there changes
    /// nothing.
    pub async fn add_after(&self, issue: Uuid, after: Uuid) -> Result<Issue> {
        if issue == after {
            bail!("a task cannot come after itself");
        }
        let issues = IssueService::new(&self.db);
        let (task, before) = (issues.get(issue).await?, issues.get(after).await?);
        same_workspace(&task, &before)?;
        let links = IssueLinkService::new(&self.db);
        if links.reach(before.id, true).await?.contains(&task.id) {
            bail!(
                "{a} cannot come after {b}: {b} already comes after {a}",
                a = task.issue_key,
                b = before.issue_key
            );
        }
        links
            .add_after(task.id, before.id, &db::now_rfc3339())
            .await?;
        Ok(task)
    }

    /// `issue` no longer comes after `after`.
    pub async fn remove_after(&self, issue: Uuid, after: Uuid) -> Result<Issue> {
        let issues = IssueService::new(&self.db);
        let (task, before) = (issues.get(issue).await?, issues.get(after).await?);
        if !IssueLinkService::new(&self.db)
            .remove_after(task.id, before.id)
            .await?
        {
            bail!(
                "{} does not come after {}",
                task.issue_key,
                before.issue_key
            );
        }
        self.start_if_free(&[task.id]).await;
        IssueService::new(&self.db).get(task.id).await
    }

    /// A link edit can free a parent's sub-tasks, so each is asked again.
    async fn start_sub_tasks_if_free(&self, parent: Uuid) -> Result<()> {
        let subs = IssueLinkService::new(&self.db).sub_task_ids(parent).await?;
        self.start_if_free(&subs).await;
        Ok(())
    }

    /// Refuses a parent that is itself a sub-task, since the split is one
    /// level, and one with a pull request or a live run, since a task either
    /// has sub-tasks or a pull request.
    pub(crate) async fn check_can_have_sub_tasks(&self, parent: &Issue) -> Result<()> {
        if parent.pr_number.is_some() {
            bail!(
                "{} has a pull request; a task with a pull request cannot have sub-tasks",
                parent.issue_key
            );
        }
        if RunService::new(&self.db)
            .live_on(parent.id)
            .await?
            .is_some()
        {
            bail!(
                "a run is live on {}; cancel it or let it finish before giving it sub-tasks",
                parent.issue_key
            );
        }
        let Some(above) = IssueLinkService::new(&self.db).parent_of(parent.id).await? else {
            return Ok(());
        };
        let above = IssueService::new(&self.db).get(above).await?;
        bail!(
            "{} is a sub-task of {}; a sub-task cannot have sub-tasks",
            parent.issue_key,
            above.issue_key
        )
    }
}

fn same_workspace(a: &Issue, b: &Issue) -> Result<()> {
    if a.workspace_id != b.workspace_id {
        bail!(
            "{} is in another workspace than {}",
            a.issue_key,
            b.issue_key
        );
    }
    Ok(())
}
