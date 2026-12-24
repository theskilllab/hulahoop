//! People: the signed-in person and what is theirs.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::auth;
use crate::gql::{access, engine, signed_in};
use crate::model::*;
use crate::services::users::UserName;
use crate::services::{
    ApiTokenService, LumiMessageService, MemberService, UserService, WorkspaceService,
};

/// The signed-in person: who they are, their tokens, workspaces and Lumi's messages.
#[derive(Default)]
pub(in crate::gql) struct PeopleQueries;

#[Object]
impl PeopleQueries {
    /// The signed-in user and their role in the server's workspace.
    async fn me(&self, ctx: &Context<'_>) -> async_graphql::Result<Me> {
        let id = signed_in(ctx)?;
        let db = &engine(ctx).db;
        let UserName { name, email } = UserService::new(db)
            .find(id)
            .await?
            .ok_or_else(|| async_graphql::Error::new("the signed-in user no longer exists"))?;
        let workspace = auth::primary_workspace(db).await?;
        let role = MemberService::new(db)
            .role(workspace, id)
            .await?
            .unwrap_or_else(|| "member".into());
        Ok(Me {
            id,
            name,
            email,
            role,
        })
    }

    /// Who may sign up: `closed`, `invite` or `open`.
    async fn registration(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        Ok(auth::registration(&engine(ctx).db).await?)
    }

    /// The caller's own personal API tokens, newest first.
    async fn api_tokens(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ApiToken>> {
        let user = signed_in(ctx)?;
        Ok(ApiTokenService::new(&engine(ctx).db).list(user).await?)
    }

    async fn workspace_members(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<WorkspaceMember>> {
        access::member(ctx, workspace_id).await?;
        MemberService::new(&engine(ctx).db)
            .list(workspace_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn workspaces(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Workspace>> {
        let user = signed_in(ctx)?;
        Ok(WorkspaceService::new(&engine(ctx).db)
            .of_member(user)
            .await?)
    }

    /// The Lumi conversation of one workspace, oldest first.
    async fn lumi_messages(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<LumiMessage>> {
        access::member(ctx, workspace_id).await?;
        Ok(LumiMessageService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }
}
