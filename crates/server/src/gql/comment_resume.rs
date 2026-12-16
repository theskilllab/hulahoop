//! Sending a comment and resuming a Blocked task, through GraphQL: whether
//! the comment box offers "Comment and resume", and the mutation behind it,
//! which calls what the `comment_and_resume` tool calls.

use super::{access, actor, engine};
use crate::mentions::Commenter;
use crate::model::{Comment, Issue};
use crate::services::CommentService;
use async_graphql::{Context, SimpleObject};
use uuid::Uuid;

/// What "Comment and resume" did.
#[derive(SimpleObject)]
pub struct CommentSent {
    /// The comment stored.
    pub comment: Comment,
    /// Whether the task left Blocked through Resume.
    pub resumed: bool,
    /// Why the task could not be resumed; none when it was.
    pub note: Option<String>,
}

/// Whether the comment box of `issue` offers "Comment and resume".
pub(super) async fn offered(ctx: &Context<'_>, issue: &Issue) -> async_graphql::Result<bool> {
    Ok(engine(ctx).resume_offered(issue).await?)
}

/// The "Comment and resume" button: the comment is stored, then the task
/// resumes as Resume would.
pub(super) async fn send(
    ctx: &Context<'_>,
    issue_id: Uuid,
    body: String,
) -> async_graphql::Result<CommentSent> {
    access::task(ctx, issue_id).await?;
    let engine = engine(ctx);
    let sent = engine
        .comment_and_resume(issue_id, Commenter::Person(actor(ctx)), &body)
        .await?;
    Ok(CommentSent {
        comment: CommentService::new(&engine.db).get(sent.comment).await?,
        resumed: sent.resumed,
        note: sent.note,
    })
}
