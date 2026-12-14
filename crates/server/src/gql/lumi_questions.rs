//! Lumi's question on a task, as the Inbox shows it, and the Answer box.

use super::{access, actor, engine};
use crate::model::{Comment, Issue};
use crate::services::{CommentService, IssueService};
use async_graphql::Context;
use uuid::Uuid;

/// The question Lumi left open on `issue`; none on a finished task.
pub(super) async fn open(
    ctx: &Context<'_>,
    issue: &Issue,
) -> async_graphql::Result<Option<Comment>> {
    let Some(id) = issue.open_lumi_question() else {
        return Ok(None);
    };
    Ok(CommentService::new(&engine(ctx).db).find(id).await?)
}

/// The Inbox's Answer button: the answer becomes the person's comment and
/// the question closes. Returns the task as it now is.
pub(super) async fn answer(
    ctx: &Context<'_>,
    issue_id: Uuid,
    answer: &str,
) -> async_graphql::Result<Issue> {
    access::task(ctx, issue_id).await?;
    let engine = engine(ctx);
    engine
        .answer_lumi_question(issue_id, answer, actor(ctx))
        .await?;
    Ok(IssueService::new(&engine.db).get(issue_id).await?)
}
