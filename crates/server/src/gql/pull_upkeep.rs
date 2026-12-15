//! The two pull request actions through GraphQL, and a task's pull request.
//! The rules are the engine's (`pulls/upkeep.rs`), shared with the person
//! tools `rerun_failed_checks` and `update_branch`.

use super::{access, engine};
use crate::model::Issue;
use crate::pulls::PullRequest;
use async_graphql::Context;
use uuid::Uuid;

/// Re-run the failed checks of a pull request's newest commit.
pub(super) async fn rerun(
    ctx: &Context<'_>,
    repo_id: Uuid,
    number: i64,
) -> async_graphql::Result<PullRequest> {
    access::repo(ctx, repo_id).await?;
    Ok(engine(ctx).rerun_failed_checks(repo_id, number).await?)
}

/// Merge the base branch into a pull request's branch.
pub(super) async fn update(
    ctx: &Context<'_>,
    repo_id: Uuid,
    number: i64,
) -> async_graphql::Result<PullRequest> {
    access::repo(ctx, repo_id).await?;
    Ok(engine(ctx)
        .update_pull_request_branch(repo_id, number)
        .await?)
}

/// The task's cached pull request; none when it has none.
pub(super) async fn of_task(
    ctx: &Context<'_>,
    issue: &Issue,
) -> async_graphql::Result<Option<PullRequest>> {
    Ok(engine(ctx).task_pull_request(issue).await?)
}
