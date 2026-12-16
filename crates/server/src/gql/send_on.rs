//! Answering an agent's question without a turn, through GraphQL: what the
//! answer box offers besides resuming, and its "Answer without a turn"
//! button, which calls what `answer_question` with `send_on` calls.

use super::{access, actor, engine};
use crate::engine::SendOnOffer;
use crate::model::Issue;
use async_graphql::Context;
use uuid::Uuid;

/// What sending `issue` on would do; none when it cannot be sent on.
pub(super) async fn offer(
    ctx: &Context<'_>,
    issue: &Issue,
) -> async_graphql::Result<Option<SendOnOffer>> {
    Ok(engine(ctx).send_on_offer(issue).await?)
}

/// The "Answer without a turn" button: the answer stays on the task and the
/// task goes on without the agent that asked.
pub(super) async fn send(
    ctx: &Context<'_>,
    issue_id: Uuid,
    answer: String,
) -> async_graphql::Result<Issue> {
    access::task(ctx, issue_id).await?;
    Ok(engine(ctx)
        .send_on_as(issue_id, &answer, actor(ctx))
        .await?)
}
