//! Skills and memories.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::{access, engine, owner_only};
use crate::model::*;
use crate::services::{MemoryService, SkillService};

/// Writing, changing and removing skills and memories.
#[derive(Default)]
pub(in crate::gql) struct SkillMutations;

#[Object]
impl SkillMutations {
    async fn create_skill(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        name: String,
        description: Option<String>,
        source: String,
    ) -> async_graphql::Result<Skill> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .create(
                workspace_id,
                &name,
                description.as_deref().unwrap_or(""),
                &source,
            )
            .await?)
    }

    async fn update_skill(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        description: Option<String>,
        source: Option<String>,
    ) -> async_graphql::Result<Skill> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .update(
                id,
                name.as_deref(),
                description.as_deref(),
                source.as_deref(),
            )
            .await?)
    }

    async fn delete_skill(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db).delete(id).await?)
    }

    /// Write a memory by hand. `scope_ref` is the project id for `project`, the
    /// repository id for `repository`, a name for `agent` and `person`, and
    /// empty for `workspace`.
    #[allow(clippy::too_many_arguments)]
    async fn create_memory(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        scope: String,
        scope_ref: Option<String>,
        kind: String,
        title: String,
        body: String,
    ) -> async_graphql::Result<Memory> {
        access::member(ctx, workspace_id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .create(
                workspace_id,
                &scope,
                scope_ref.as_deref().unwrap_or(""),
                &kind,
                &title,
                &body,
            )
            .await?)
    }

    async fn update_memory(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        kind: Option<String>,
        title: Option<String>,
        body: Option<String>,
    ) -> async_graphql::Result<Memory> {
        access::memory(ctx, id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .edit(id, kind.as_deref(), title.as_deref(), body.as_deref())
            .await?)
    }

    /// Archive a memory (`archived: true`) or bring it back.
    async fn archive_memory(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        archived: bool,
    ) -> async_graphql::Result<Memory> {
        access::memory(ctx, id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .archive(id, archived)
            .await?)
    }

    async fn forget_memory(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        access::memory(ctx, id).await?;
        Ok(MemoryService::new(&engine(ctx).db).forget(id).await?)
    }
}
