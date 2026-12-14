//! The Ready marker through GraphQL: the toggle on a task in Backlog, and
//! whether a workspace has used the marker at all. The rule is the engine's
//! (`engine/ready.rs`); the toggle calls what `mark_task` calls.

use super::{access, engine};
use crate::model::Issue;
use crate::services::IssueService;
use async_graphql::Context;
use uuid::Uuid;

/// The toggle: mark a task in Backlog Ready or Unplanned.
pub(super) async fn set(
    ctx: &Context<'_>,
    issue_id: Uuid,
    ready: bool,
) -> async_graphql::Result<Issue> {
    access::task(ctx, issue_id).await?;
    Ok(engine(ctx).set_ready(issue_id, ready).await?)
}

/// Whether any task of the workspace, in any status, is marked Ready. The
/// marker is never cleared by a move, so the tasks themselves answer it.
pub(super) async fn marker_used(
    ctx: &Context<'_>,
    workspace_id: Uuid,
) -> async_graphql::Result<bool> {
    access::member(ctx, workspace_id).await?;
    Ok(IssueService::new(&engine(ctx).db)
        .any_ready(workspace_id)
        .await?)
}
