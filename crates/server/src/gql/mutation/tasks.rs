//! Tasks: filing, changing, linking and moving them.

use async_graphql::{Context, MaybeUndefined, Object};
use uuid::Uuid;

use crate::engine::Engine;
use crate::engine::{priority as checked_priority, CLEANUP_MOVED};
use crate::gql::links::SubTaskLinked;
use crate::gql::{access, actor, engine, links, ready, signed_in};
use crate::model::*;
use crate::services::issues::TextField;
use crate::services::{
    CommentService, IssueLinkService, IssueService, ProjectService, RepoService, RunService,
};
use crate::tasks::NewIssue;

/// Creating and changing a task, its sub-tasks and links, and the moves a person makes.
#[derive(Default)]
pub(in crate::gql) struct TaskMutations;

#[Object]
impl TaskMutations {
    #[allow(clippy::too_many_arguments)]
    async fn create_issue(
        &self,
        ctx: &Context<'_>,
        // Optional: a project or a repository already names the workspace, and the
        // older callers predate the field.
        workspace_id: Option<Uuid>,
        project_id: Option<Uuid>,
        repo_id: Option<Uuid>,
        title: String,
        body: String,
        priority: Option<String>,
        due_date: Option<String>,
        assignee_type: Option<String>,
        assignee_id: Option<String>,
        // Optional; it has to be a milestone of the same workspace.
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Issue> {
        signed_in(ctx)?;
        if let Some(id) = workspace_id {
            access::member(ctx, id).await?;
        }
        if let Some(id) = project_id {
            access::project(ctx, id).await?;
        }
        if let Some(id) = repo_id {
            access::repo(ctx, id).await?;
        }
        engine(ctx)
            .create_issue(NewIssue {
                workspace_id,
                project_id,
                repo_id,
                title,
                body,
                priority,
                due_date,
                assignee_type,
                assignee_id,
                milestone_id,
            })
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Files a sub-task of a task from a title alone; it takes the parent's
    /// project, priority and milestone and goes last in the order.
    async fn create_sub_task(
        &self,
        ctx: &Context<'_>,
        parent_id: Uuid,
        title: String,
    ) -> async_graphql::Result<Issue> {
        Box::pin(links::create(ctx, parent_id, &title)).await
    }

    /// Makes a task the last sub-task of another, moving it from the parent
    /// it had.
    async fn link_sub_task(
        &self,
        ctx: &Context<'_>,
        parent_id: Uuid,
        issue_id: Uuid,
    ) -> async_graphql::Result<SubTaskLinked> {
        Box::pin(links::link(ctx, parent_id, issue_id)).await
    }

    /// Takes a sub-task out of its parent; returns the task.
    async fn detach_sub_task(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        Box::pin(links::detach(ctx, issue_id)).await
    }

    /// Puts a parent's sub-tasks in the order given, which names each once.
    async fn reorder_sub_tasks(
        &self,
        ctx: &Context<'_>,
        parent_id: Uuid,
        issue_ids: Vec<Uuid>,
    ) -> async_graphql::Result<Issue> {
        Box::pin(links::reorder(ctx, parent_id, &issue_ids)).await
    }

    /// The first task comes after the second; a circle is refused.
    async fn add_after_link(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        after_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        access::task(ctx, after_id).await?;
        Ok(engine(ctx).add_after(issue_id, after_id).await?)
    }

    /// The first task no longer comes after the second.
    async fn remove_after_link(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        after_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        access::task(ctx, after_id).await?;
        Ok(Box::pin(engine(ctx).remove_after(issue_id, after_id)).await?)
    }

    #[allow(clippy::too_many_arguments)]
    async fn update_issue(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        title: Option<String>,
        body: Option<String>,
        priority: Option<String>,
        // `null` clears the date; leaving the argument out keeps it.
        due_date: MaybeUndefined<String>,
        // `assigneeType: null` clears the assignee; leaving it out keeps it.
        assignee_type: MaybeUndefined<String>,
        assignee_id: Option<String>,
        // A project brings its first repository; `null` takes the task out of
        // any project and leaves it repo-less. Leaving it out keeps both. Only
        // while no run is live, because a run is working in the old place.
        project_id: MaybeUndefined<Uuid>,
    ) -> async_graphql::Result<Issue> {
        let engine = engine(ctx);
        let issue = access::task(ctx, id).await?;
        if let MaybeUndefined::Value(project) = project_id {
            access::project(ctx, project).await?;
        }
        let project = match project_id {
            MaybeUndefined::Undefined => None,
            MaybeUndefined::Null => Some(None),
            MaybeUndefined::Value(project) => Some(Some(project)),
        };
        if let Some(project) = project {
            if project != issue.project_id {
                set_issue_project(engine, &issue, project).await?;
            }
        }
        let priority = match priority {
            Some(value) => Some(
                checked_priority(Some(&value))
                    .map_err(|e| async_graphql::Error::new(e.to_string()))?
                    .to_string(),
            ),
            None => None,
        };
        match due_date {
            MaybeUndefined::Undefined => {}
            MaybeUndefined::Null => engine.set_due_date(id, "").await?,
            MaybeUndefined::Value(value) => engine
                .set_due_date(id, &value)
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?,
        }
        match assignee_type {
            MaybeUndefined::Undefined => {}
            MaybeUndefined::Null => engine.assign_issue(id, None, None).await?,
            MaybeUndefined::Value(kind) => engine
                .assign_issue(id, Some(&kind), assignee_id.as_deref())
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?,
        }
        for (field, value) in [
            (TextField::Title, title),
            (TextField::Body, body),
            (TextField::Priority, priority),
        ] {
            if let Some(value) = value {
                IssueService::new(&engine.db)
                    .set_text(id, field, &value)
                    .await?;
            }
        }
        Ok(IssueService::new(&engine.db).get(id).await?)
    }

    /// The pull request merged, which is what closes a task.
    /// A task with no repository just closes.
    /// Reads the merge from GitHub and records it: the revision a merge produced
    /// is GitHub's fact, so pressing the button asks GitHub rather than a person.
    async fn merge_issue(&self, ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).merge_issue_as(issue_id, actor(ctx))).await?)
    }

    /// Back to To do, for work that is queued again after a merge or an abandon.
    async fn reopen_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).reopen_as(issue_id, actor(ctx))).await?)
    }

    /// The move a person makes by hand, as the document declares it: a blocked
    /// task has the exits its workflow lists, and no others.
    async fn move_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        status: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        let target = hulahoop_core::IssueStatus::parse(&status)
            .ok_or_else(|| async_graphql::Error::new(format!("`{status}` names no status")))?;
        Ok(Box::pin(engine(ctx).move_declared_as(issue_id, target, actor(ctx))).await?)
    }

    /// Backlog and To do are the same task on either side of the human's line.
    async fn plan_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        planned: bool,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).plan_as(issue_id, planned, actor(ctx))).await?)
    }

    async fn add_comment(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        body: String,
    ) -> async_graphql::Result<Comment> {
        access::task(ctx, issue_id).await?;
        let engine = engine(ctx);
        // Mentions are acted on after the comment is stored, and each one adds
        // a note of its own, so the comment is fetched by id, not as the newest.
        let id = Box::pin(engine.human_comment(issue_id, actor(ctx), &body)).await?;
        Ok(CommentService::new(&engine.db).get(id).await?)
    }

    /// Mark a task in Backlog Ready, or with `false`, Unplanned.
    async fn set_issue_ready(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        ready: bool,
    ) -> async_graphql::Result<Issue> {
        ready::set(ctx, issue_id, ready).await
    }
}

/// Moves a task into a project (taking its repository when it has exactly one)
/// or out of every
/// project (leaving it repo-less). Refused while a run is live: that run is
/// working in the old place and would finish against the new one. The
/// checkout the task had in the old place is deleted by a runner job, and one
/// still queued for the place it moves back to is dropped.
async fn set_issue_project(
    engine: &Engine,
    issue: &Issue,
    project_id: Option<Uuid>,
) -> async_graphql::Result<()> {
    let live = RunService::new(&engine.db).live_on(issue.id).await?;
    if live.is_some() {
        return Err(async_graphql::Error::new(
            "a run is live on this task; cancel it or let it finish before changing the project",
        ));
    }
    let repo_id = match project_id {
        Some(project) => {
            let workspace = ProjectService::new(&engine.db)
                .find(project)
                .await?
                .map(|found| found.workspace_id);
            if workspace != Some(issue.workspace_id) {
                return Err(async_graphql::Error::new(
                    "that project is not in this task's workspace",
                ));
            }
            RepoService::new(&engine.db).sole_of(project).await?
        }
        None => None,
    };
    IssueService::new(&engine.db)
        .move_to(issue.id, project_id, repo_id)
        .await?;
    // A choice made in the old project means nothing in the new one.
    IssueService::new(&engine.db)
        .forget_repo_choice(issue.id)
        .await?;
    // Nor does a split: the task leaves it, and the order closes around it.
    IssueLinkService::new(&engine.db).unlink(issue.id).await?;
    if let Err(error) = engine.queue_cleanup(issue, CLEANUP_MOVED).await {
        tracing::warn!(issue = %issue.id, %error, "could not queue the cleanup of the old checkout");
    }
    let moved = IssueService::new(&engine.db).get(issue.id).await?;
    if let Err(error) = engine.keep_current_checkout(&moved).await {
        tracing::warn!(issue = %issue.id, %error, "could not keep the checkout of the new place");
    }
    Ok(())
}
