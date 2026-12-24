//! Release drafts and their notes.

use async_graphql::{Context, Object, ID};
use uuid::Uuid;

use crate::gql::release_drafts::{NewReleaseInput, ReleaseChangeInput};
use crate::gql::release_notes::{ReleaseNotesWriting, WriteArgs};
use crate::gql::{release_drafts, release_notes};
use crate::release_drafts::ReleaseRead;

/// Saving, changing, deleting and publishing a release draft, and writing its notes.
#[derive(Default)]
pub(in crate::gql) struct ReleaseMutations;

#[Object]
impl ReleaseMutations {
    /// Save a release draft; its target is resolved to a commit on GitHub.
    async fn create_release(
        &self,
        ctx: &Context<'_>,
        input: NewReleaseInput,
    ) -> async_graphql::Result<ReleaseRead> {
        release_drafts::create(ctx, input).await
    }

    /// Change a draft; a field left out keeps its value.
    async fn update_release(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: ReleaseChangeInput,
    ) -> async_graphql::Result<ReleaseRead> {
        release_drafts::update(ctx, id, input).await
    }

    /// Delete a draft.
    async fn delete_release(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<bool> {
        release_drafts::delete(ctx, id).await
    }

    /// Publish a release draft: the tag and the release page on GitHub, made
    /// as the GitHub App. Answers the release, still a draft with
    /// `publishError` when GitHub did not make it.
    async fn publish_release(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<ReleaseRead> {
        release_drafts::publish(ctx, id).await
    }

    /// Ask for a release's notes to be written from its ticked tasks, with
    /// `Repo.releasePreview`'s arguments. Notes written for the same tasks
    /// are returned as they stand unless `again`.
    async fn write_release_notes(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        commit: Option<String>,
        #[graphql(default = false)] prerelease: bool,
        #[graphql(default)] left_out: Vec<ID>,
        #[graphql(default = false)] again: bool,
    ) -> async_graphql::Result<ReleaseNotesWriting> {
        let args = WriteArgs {
            repo_id,
            commit,
            prerelease,
            left_out,
            again,
        };
        release_notes::write(ctx, args).await
    }
}
