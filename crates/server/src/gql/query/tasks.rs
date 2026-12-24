//! Tasks: the board and what hangs off a task.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::proposals::{self, TaskProposal};
use crate::gql::{access, engine, reads, ready};
use crate::model::*;
use crate::services::{
    ArtifactService, CommentService, IssueService, MilestoneService, ReviewService,
};

/// Tasks and what hangs off them: proposals, reviews, comments, milestones and artifacts.
#[derive(Default)]
pub(in crate::gql) struct TaskQueries;

#[Object]
impl TaskQueries {
    /// A workspace's open proposed tasks, newest first. A person who is not
    /// a member of it gets an error and none.
    async fn task_proposals(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<TaskProposal>> {
        proposals::open(ctx, workspace_id).await
    }

    /// Whether any task of the workspace has been marked Ready, in any status.
    async fn ready_marker_used(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<bool> {
        ready::marker_used(ctx, workspace_id).await
    }

    async fn issues(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        status: Option<String>,
        // Finished tasks (done or cancelled) are hidden unless asked for; a
        // status filter that names one of them shows it either way.
        #[graphql(default = false)] include_done: bool,
        // Leaves out every sub-task, so a list of parents reads them nested.
        #[graphql(default = false)] top_level: bool,
    ) -> async_graphql::Result<Vec<Issue>> {
        access::member(ctx, workspace_id).await?;
        let include_done = include_done || status.is_some();
        Ok(IssueService::new(&engine(ctx).db)
            .list(
                workspace_id,
                project_id,
                status.as_deref(),
                include_done,
                top_level,
                None,
            )
            .await?)
    }

    /// How many finished tasks the Active view hides, for its "+N" toggle.
    async fn done_issue_count(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        #[graphql(default)] project_ids: Vec<Uuid>,
        #[graphql(default = false)] no_project: bool,
    ) -> async_graphql::Result<i64> {
        access::member(ctx, workspace_id).await?;
        Ok(IssueService::new(&engine(ctx).db)
            .finished_count(workspace_id, &project_ids, no_project)
            .await?)
    }

    async fn issue(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Issue>> {
        reads::issue(ctx, id).await
    }

    async fn reviews(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Vec<Review>> {
        access::task(ctx, issue_id).await?;
        Ok(ReviewService::new(&engine(ctx).db)
            .of_issue(issue_id)
            .await?)
    }

    async fn comments(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Vec<Comment>> {
        access::task(ctx, issue_id).await?;
        Ok(CommentService::new(&engine(ctx).db)
            .thread(issue_id, false)
            .await?)
    }

    async fn milestones(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Milestone>> {
        access::member(ctx, workspace_id).await?;
        Ok(MilestoneService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    async fn milestone(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<Option<Milestone>> {
        reads::milestone(ctx, id).await
    }

    async fn artifacts(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Vec<Artifact>> {
        access::member(ctx, workspace_id).await?;
        Ok(ArtifactService::new(&engine(ctx).db)
            .list(workspace_id, milestone_id)
            .await?)
    }

    async fn artifact(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<Option<Artifact>> {
        reads::artifact(ctx, id).await
    }
}
