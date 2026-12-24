//! Artifacts and their files.

use async_graphql::{Context, Object};
use base64::engine::general_purpose::STANDARD;
use uuid::Uuid;

use crate::gql::{access, engine, owner_only};
use crate::model::*;
use crate::services::ArtifactService;

/// Storing, changing, moving and deleting artifacts and their files.
#[derive(Default)]
pub(in crate::gql) struct ArtifactMutations;

#[Object]
impl ArtifactMutations {
    /// Files arrive base64-encoded so the mutation stays one JSON body; the server
    /// writes the bytes and keeps the row as the index.
    #[allow(clippy::too_many_arguments)]
    async fn create_artifact(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
        // Set to attach the file to a task; the task's runs then read it.
        issue_id: Option<Uuid>,
        title: Option<String>,
        filename: String,
        mime: Option<String>,
        content_base64: String,
    ) -> async_graphql::Result<Artifact> {
        access::member(ctx, workspace_id).await?;
        if let Some(project_id) = project_id {
            access::project(ctx, project_id).await?;
        }
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        use base64::Engine as _;
        let bytes = STANDARD
            .decode(content_base64.trim())
            .map_err(|e| async_graphql::Error::new(format!("the file is not valid base64: {e}")))?;
        if bytes.len() as u64 > hulahoop_core::ARTIFACT_LIMIT_BYTES {
            return Err(async_graphql::Error::new(
                "that file is larger than the artifact limit (500 MB)",
            ));
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .store(
                workspace_id,
                project_id,
                milestone_id,
                issue_id,
                title.unwrap_or_default(),
                filename,
                mime,
                &bytes,
            )
            .await?)
    }

    /// A document artifact: type, Markdown content, author, owned by a task or a
    /// milestone. Add its files with `addArtifactFile`.
    #[allow(clippy::too_many_arguments)]
    async fn create_artifact_document(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        title: String,
        #[graphql(name = "type")] artifact_type: String,
        content: Option<String>,
        issue_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
        author: Option<String>,
        author_is_agent: Option<bool>,
    ) -> async_graphql::Result<Artifact> {
        access::member(ctx, workspace_id).await?;
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .create_document(
                workspace_id,
                title,
                artifact_type,
                content.unwrap_or_default(),
                issue_id,
                milestone_id,
                author.unwrap_or_else(|| "You".into()),
                author_is_agent.unwrap_or(false),
            )
            .await?)
    }

    async fn update_artifact(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        title: Option<String>,
        #[graphql(name = "type")] artifact_type: Option<String>,
        content: Option<String>,
    ) -> async_graphql::Result<Artifact> {
        access::artifact(ctx, id).await?;
        Ok(ArtifactService::new(&engine(ctx).db)
            .update(id, title, artifact_type, content)
            .await?)
    }

    /// Change what the artifact belongs to: exactly one of a task or a milestone.
    async fn move_artifact(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        issue_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Artifact> {
        access::artifact(ctx, id).await?;
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .move_to(id, issue_id, milestone_id)
            .await?)
    }

    async fn add_artifact_file(
        &self,
        ctx: &Context<'_>,
        artifact_id: Uuid,
        filename: String,
        mime: Option<String>,
        content_base64: String,
    ) -> async_graphql::Result<ArtifactFile> {
        access::artifact(ctx, artifact_id).await?;
        use base64::Engine as _;
        let bytes = STANDARD
            .decode(content_base64.trim())
            .map_err(|e| async_graphql::Error::new(format!("the file is not valid base64: {e}")))?;
        if bytes.len() as u64 > hulahoop_core::ARTIFACT_LIMIT_BYTES {
            return Err(async_graphql::Error::new(
                "that file is larger than the artifact limit (500 MB)",
            ));
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .add_file(artifact_id, filename, mime, &bytes)
            .await?)
    }

    async fn remove_artifact_file(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<bool> {
        access::artifact_file(ctx, id).await?;
        Ok(ArtifactService::new(&engine(ctx).db)
            .remove_file(id)
            .await?)
    }

    async fn delete_artifact(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(ArtifactService::new(&engine(ctx).db).delete(id).await?)
    }
}
