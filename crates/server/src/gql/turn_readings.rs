//! A turn a decision model's reading stopped, through GraphQL: what the card
//! shows while the task waits on it, and its "Continue" button,
//! which calls what the `pass_turn` person tool calls.

use super::{access, actor, engine};
use crate::engine::StoppedTurn;
use crate::model::Issue;
use async_graphql::Context;
use uuid::Uuid;

/// The stop `issue` waits on; none when it waits on nothing of the kind.
pub(super) async fn stopped(
    ctx: &Context<'_>,
    issue: &Issue,
) -> async_graphql::Result<Option<StoppedTurn>> {
    Ok(engine(ctx).stopped_turn(issue).await?)
}

/// The card's "Continue" button: the task goes on to the next agent.
pub(super) async fn pass(ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Issue> {
    access::task(ctx, issue_id).await?;
    Ok(engine(ctx).pass_turn_as(issue_id, actor(ctx)).await?)
}
