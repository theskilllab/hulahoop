//! Sub-tasks and `after` links through GraphQL: the fields on a task and the
//! mutations a person makes them with. The rules are the engine's
//! (`sub_tasks.rs`); a refusal reaches the caller in its words.

use super::link_loader::{LinkLoader, ParentOf, SubTasksOf};
use super::{access, engine};
use crate::model::Issue;
use crate::services::IssueLinkService;
use crate::sub_tasks::Linked;
use async_graphql::dataloader::DataLoader;
use async_graphql::{Context, SimpleObject};
use uuid::Uuid;

/// A task made a sub-task, and the parent it was moved from.
#[derive(SimpleObject)]
pub struct SubTaskLinked {
    pub issue: Issue,
    /// The parent it had before; null when it had none or already had this one.
    pub moved_from: Option<Issue>,
}

impl From<Linked> for SubTaskLinked {
    fn from(linked: Linked) -> Self {
        Self {
            issue: linked.issue,
            moved_from: linked.moved_from,
        }
    }
}

fn loader<'a>(ctx: &'a Context<'_>) -> &'a DataLoader<LinkLoader> {
    ctx.data_unchecked::<DataLoader<LinkLoader>>()
}

/// The task's parent, batched with the other tasks of the request.
pub async fn parent(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Issue>> {
    Ok(loader(ctx).load_one(ParentOf(id)).await?)
}

/// The task's sub-tasks in order, batched with the other tasks of the request.
pub async fn sub_tasks(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Vec<Issue>> {
    Ok(loader(ctx)
        .load_one(SubTasksOf(id))
        .await?
        .unwrap_or_default())
}

/// The tasks this one comes after (`before`), or those that come after it.
pub async fn direct(
    ctx: &Context<'_>,
    id: Uuid,
    before: bool,
) -> async_graphql::Result<Vec<Issue>> {
    Ok(IssueLinkService::new(&engine(ctx).db)
        .direct(id, before)
        .await?)
}

/// The new sub-task.
pub async fn create(ctx: &Context<'_>, parent: Uuid, title: &str) -> async_graphql::Result<Issue> {
    access::task(ctx, parent).await?;
    Ok(engine(ctx).create_sub_task(parent, title).await?)
}

/// The task made a sub-task, with the parent it moved from.
pub async fn link(
    ctx: &Context<'_>,
    parent: Uuid,
    child: Uuid,
) -> async_graphql::Result<SubTaskLinked> {
    access::task(ctx, parent).await?;
    access::task(ctx, child).await?;
    Ok(engine(ctx).link_sub_task(child, parent).await?.into())
}

/// The task that was detached.
pub async fn detach(ctx: &Context<'_>, child: Uuid) -> async_graphql::Result<Issue> {
    access::task(ctx, child).await?;
    Ok(engine(ctx).detach_sub_task(child).await?.issue)
}

/// The parent, its sub-tasks in the new order.
pub async fn reorder(
    ctx: &Context<'_>,
    parent: Uuid,
    order: &[Uuid],
) -> async_graphql::Result<Issue> {
    access::task(ctx, parent).await?;
    Ok(engine(ctx).reorder_sub_tasks(parent, order).await?)
}
