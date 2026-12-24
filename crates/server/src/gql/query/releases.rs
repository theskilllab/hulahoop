//! Releases and routines.

use async_graphql::{Context, Object, ID};
use uuid::Uuid;

use crate::gql::{release_drafts, routines};
use crate::release_drafts::{ReleaseAccess, ReleaseRead};
use crate::routines::routine::Routine;

/// Routines, releases and who may make them.
#[derive(Default)]
pub(in crate::gql) struct ReleaseQueries;

#[Object]
impl ReleaseQueries {
    /// The workspace's routines, oldest first; members only.
    async fn routines(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Routine>> {
        routines::list(ctx, workspace_id).await
    }

    /// The releases made from a milestone, newest first; members only.
    async fn releases(
        &self,
        ctx: &Context<'_>,
        milestone_id: ID,
    ) -> async_graphql::Result<Vec<ReleaseRead>> {
        release_drafts::list(ctx, milestone_id).await
    }

    /// One release; null for an unknown id.
    async fn release(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<Option<ReleaseRead>> {
        release_drafts::one(ctx, id).await
    }

    /// Whether the GitHub App may publish a release to the repository.
    async fn release_access(
        &self,
        ctx: &Context<'_>,
        repo_id: ID,
    ) -> async_graphql::Result<ReleaseAccess> {
        release_drafts::access(ctx, repo_id).await
    }
}
