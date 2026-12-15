//! Written release notes through GraphQL: where a writing stands, shown on
//! `ReleasePreview` and `Release`, and `writeReleaseNotes`, which asks for
//! them through the engine method the person tool calls.

use super::{engine, release_drafts, signed_in};
use crate::release_notes::{NotesState, NotesWriting, WriteNotes};
use async_graphql::{Context, Enum, SimpleObject, ID};
use uuid::Uuid;

/// The state of a writing.
#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseNotesState {
    /// Nothing is written: no writer, no ticked task, never asked, or the
    /// notes are a person's own.
    None,
    Writing,
    Ready,
    Failed,
}

/// Where the writing of a release's notes stands.
#[derive(SimpleObject)]
pub struct ReleaseNotesWriting {
    pub state: ReleaseNotesState,
    /// True only when the notes shown are the written text.
    pub written: bool,
    /// Why the last writing failed.
    pub reason: Option<String>,
    /// The ticked tasks the notes are about.
    pub task_count: i64,
}

impl From<NotesWriting> for ReleaseNotesWriting {
    fn from(writing: NotesWriting) -> Self {
        ReleaseNotesWriting {
            state: match writing.state {
                NotesState::None => ReleaseNotesState::None,
                NotesState::Writing => ReleaseNotesState::Writing,
                NotesState::Ready => ReleaseNotesState::Ready,
                NotesState::Failed => ReleaseNotesState::Failed,
            },
            written: writing.written,
            reason: writing.reason,
            task_count: writing.task_count,
        }
    }
}

/// The arguments of `writeReleaseNotes`, as `Repo.releasePreview` takes them.
pub(super) struct WriteArgs {
    pub repo_id: Uuid,
    pub commit: Option<String>,
    pub prerelease: bool,
    pub left_out: Vec<ID>,
    pub again: bool,
}

/// The resolver behind `writeReleaseNotes`.
pub(super) async fn write(
    ctx: &Context<'_>,
    args: WriteArgs,
) -> async_graphql::Result<ReleaseNotesWriting> {
    let ask = WriteNotes {
        repo_id: args.repo_id,
        commit: args.commit,
        prerelease: args.prerelease,
        left_out: release_drafts::tasks(&args.left_out)?,
        again: args.again,
    };
    let writing = engine(ctx)
        .write_release_notes(signed_in(ctx)?, ask)
        .await?;
    Ok(writing.into())
}
