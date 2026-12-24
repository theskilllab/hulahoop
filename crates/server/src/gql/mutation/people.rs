//! People: registration, members and API tokens.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::auth;
use crate::gql::{auth_error, engine, owner_only, signed_in};
use crate::model::*;

/// Who may sign up, a member's role and removal, and personal API tokens.
#[derive(Default)]
pub(in crate::gql) struct PeopleMutations;

#[Object]
impl PeopleMutations {
    /// Owners only: who may sign up (`closed`, `invite` or `open`).
    async fn set_registration(
        &self,
        ctx: &Context<'_>,
        mode: String,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        auth::set_registration(&engine(ctx).db, &mode).await?;
        Ok(true)
    }

    /// Owners only: promote or demote a member. The last owner cannot be demoted.
    async fn set_member_role(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        user_id: Uuid,
        role: String,
    ) -> async_graphql::Result<bool> {
        auth::set_member_role(
            &engine(ctx).db,
            signed_in(ctx)?,
            workspace_id,
            user_id,
            &role,
        )
        .await
        .map_err(auth_error)?;
        Ok(true)
    }

    /// Owners only: take someone off the workspace. The last owner cannot go.
    async fn remove_member(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> async_graphql::Result<bool> {
        auth::remove_member(&engine(ctx).db, signed_in(ctx)?, workspace_id, user_id)
            .await
            .map_err(auth_error)?;
        Ok(true)
    }

    /// A personal API token for the caller. Its value is returned once.
    async fn create_api_token(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<CreatedApiToken> {
        let (id, token) = auth::create_api_token(&engine(ctx).db, signed_in(ctx)?, &name)
            .await
            .map_err(auth_error)?;
        Ok(CreatedApiToken { id, token })
    }

    /// Revokes one of the caller's own tokens.
    async fn revoke_api_token(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        auth::revoke_api_token(&engine(ctx).db, signed_in(ctx)?, id)
            .await
            .map_err(auth_error)
    }
}
