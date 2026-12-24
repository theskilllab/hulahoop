//! Turns: starting, stopping and answering them.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::{access, actor, comment_resume, engine, send_on, turn_readings};
use crate::model::*;

/// Starting and cancelling a run, and what a person does with a stopped task.
#[derive(Default)]
pub(in crate::gql) struct TurnMutations;

#[Object]
impl TurnMutations {
    /// Start a turn on a task. `agentId` names who works it; without one the
    /// workflow's queue decides, and only a workflow naming `Any agent` falls back
    /// to the project's bindings.
    async fn start_run(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        agent_id: Option<Uuid>,
        parent_run_id: Option<Uuid>,
    ) -> async_graphql::Result<Run> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).start_run(issue_id, agent_id, parent_run_id)).await?)
    }

    async fn cancel_run(&self, ctx: &Context<'_>, run_id: Uuid) -> async_graphql::Result<Run> {
        access::run(ctx, run_id).await?;
        Ok(Box::pin(engine(ctx).cancel_run(run_id)).await?)
    }

    async fn abandon_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        reason: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).abandon_issue_as(issue_id, &reason, actor(ctx))).await?)
    }

    async fn resume_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        answer: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).resume_issue_as(issue_id, &answer, actor(ctx))).await?)
    }

    /// Answer an agent's question without a turn: the answer stays on the
    /// task for the next agent, and the task goes where the asker's finished
    /// turn would have sent it.
    async fn send_on_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        answer: String,
    ) -> async_graphql::Result<Issue> {
        Box::pin(send_on::send(ctx, issue_id, answer)).await
    }

    /// Comment on a Blocked task and resume it as Resume would, so the
    /// agent that starts reads the comment. Refused, writing nothing, where
    /// the plain Resume is not offered.
    async fn comment_and_resume(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        body: String,
    ) -> async_graphql::Result<comment_resume::CommentSent> {
        Box::pin(comment_resume::send(ctx, issue_id, body)).await
    }

    /// Pass a turn the decision model stopped: the task goes on to the next
    /// agent as if the reading had not stopped it.
    async fn pass_turn(&self, ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Issue> {
        Box::pin(turn_readings::pass(ctx, issue_id)).await
    }

    async fn request_changes(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        body: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).request_changes_as(issue_id, &body, actor(ctx))).await?)
    }

    async fn clear_run_cap(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(engine(ctx).clear_run_cap(issue_id).await?)
    }
}
