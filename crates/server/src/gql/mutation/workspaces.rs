//! Workspaces and Lumi.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::lumi::LumiAction;
use crate::gql::{actor, engine, lumi, lumi_questions, owner_only, routines};
use crate::model::*;

/// Creating and changing a workspace, and asking, undoing and answering Lumi.
#[derive(Default)]
pub(in crate::gql) struct WorkspaceMutations;

#[Object]
impl WorkspaceMutations {
    async fn create_workspace(
        &self,
        ctx: &Context<'_>,
        name: String,
        prefix: Option<String>,
    ) -> async_graphql::Result<Workspace> {
        owner_only(ctx).await?;
        engine(ctx)
            .create_workspace(&name, prefix.as_deref(), actor(ctx))
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Renaming a workspace or changing its prefix also rewrites the keys of the
    /// issues filed with no project, because the prefix is part of the key.
    async fn update_workspace(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        default_prefix: Option<String>,
    ) -> async_graphql::Result<Workspace> {
        owner_only(ctx).await?;
        engine(ctx)
            .update_workspace(id, name, default_prefix)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// The harness and model Lumi answers with, a workspace setting.
    async fn set_workspace_lumi(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        harness: String,
        model: String,
    ) -> async_graphql::Result<Workspace> {
        owner_only(ctx).await?;
        engine(ctx)
            .set_workspace_lumi(workspace_id, &harness, &model)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Ask Lumi. The question is stored at once; the answer arrives as its own
    /// message when the runner finishes, so the panel polls `lumiMessages`.
    async fn ask_lumi(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        text: String,
        context: Option<String>,
    ) -> async_graphql::Result<LumiMessage> {
        Box::pin(lumi::ask(ctx, workspace_id, &text, context.as_deref())).await
    }

    /// Put back one of Lumi's changes, as the signed-in person.
    async fn undo_lumi_action(
        &self,
        ctx: &Context<'_>,
        call_id: Uuid,
    ) -> async_graphql::Result<LumiAction> {
        lumi::undo(ctx, call_id).await
    }

    /// Answer the question Lumi left on a task: the answer becomes the
    /// person's comment on it and the question leaves the Inbox.
    async fn answer_lumi_question(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        answer: String,
    ) -> async_graphql::Result<Issue> {
        Box::pin(lumi_questions::answer(ctx, issue_id, &answer)).await
    }

    /// Set the IANA time zone the workspace's routines keep time in; owner only.
    async fn set_workspace_time_zone(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        time_zone: String,
    ) -> async_graphql::Result<Workspace> {
        routines::set_time_zone(ctx, workspace_id, &time_zone).await
    }
}
