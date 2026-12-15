//! A repository's releases as GraphQL shows them: `Repo.releases` and
//! `Repo.releasePreview`. The names leave `Release` free for a stored draft.

use super::release_notes::ReleaseNotesWriting;
use super::{engine, release_drafts};
use crate::model::Issue;
use crate::services::releases::{
    ReleaseService, ReleaseTag as Tag, ReleaseTask as Task, RepoReleases as Releases,
};
use async_graphql::{Context, SimpleObject, ID};
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// Everything known about a repository's releases.
#[derive(SimpleObject)]
pub struct RepoReleases {
    /// False until a fetch has recorded the base line.
    pub known: bool,
    /// Newest first.
    pub releases: Vec<ReleaseTag>,
    /// Oldest merge first; tasks with `onBase` false last.
    pub unreleased: Vec<ReleaseTask>,
    /// The next patch after the last full release.
    pub suggested_version: Option<String>,
}

/// One tag that is a release, and the finished tasks it brought.
#[derive(SimpleObject)]
pub struct ReleaseTag {
    pub tag: String,
    pub revision: String,
    pub prerelease: bool,
    pub tagged_at: Option<DateTime<Utc>>,
    pub previous_tag: Option<String>,
    /// Oldest merge first.
    pub tasks: Vec<ReleaseTask>,
}

/// A finished task as a release lists it.
#[derive(SimpleObject)]
pub struct ReleaseTask {
    pub issue: Issue,
    pub merge_revision: String,
    /// False when the merge is not on the base line as of the last fetch.
    pub on_base: bool,
}

/// What a release made at a commit would hold.
#[derive(SimpleObject)]
pub struct ReleasePreview {
    /// The commit resolved, in full.
    pub revision: String,
    pub previous_tag: Option<String>,
    pub suggested_version: Option<String>,
    pub tasks: Vec<ReleaseTask>,
    /// The notes a draft of it would start with: the written text for its
    /// ticked tasks, or one line per task.
    pub notes: String,
    pub notes_writing: ReleaseNotesWriting,
}

/// The resolver behind `Repo.releases`.
pub(super) async fn releases(
    ctx: &Context<'_>,
    repo_id: Uuid,
) -> async_graphql::Result<RepoReleases> {
    let read = ReleaseService::new(&engine(ctx).db).read(repo_id).await?;
    Ok(RepoReleases::from(read))
}

/// The resolver behind `Repo.releasePreview`.
pub(super) async fn preview(
    ctx: &Context<'_>,
    repo_id: Uuid,
    commit: Option<String>,
    prerelease: bool,
    left_out: &[ID],
) -> async_graphql::Result<ReleasePreview> {
    let left_out = release_drafts::tasks(left_out)?;
    let engine = engine(ctx);
    let preview = ReleaseService::new(&engine.db)
        .preview(repo_id, commit.as_deref(), prerelease)
        .await?;
    let notes = engine
        .preview_notes(repo_id, &preview.tasks, &left_out)
        .await?;
    Ok(ReleasePreview {
        notes: notes.text,
        notes_writing: notes.writing.into(),
        revision: preview.revision,
        previous_tag: preview.previous_tag,
        suggested_version: preview.suggested_version,
        tasks: tasks(preview.tasks),
    })
}

impl From<Releases> for RepoReleases {
    fn from(read: Releases) -> Self {
        RepoReleases {
            known: read.known,
            releases: read.releases.into_iter().map(ReleaseTag::from).collect(),
            unreleased: tasks(read.unreleased),
            suggested_version: read.suggested_version,
        }
    }
}

impl From<Tag> for ReleaseTag {
    fn from(tag: Tag) -> Self {
        ReleaseTag {
            tagged_at: tag.tagged_at.as_deref().and_then(parse_time),
            tag: tag.tag,
            revision: tag.revision,
            prerelease: tag.prerelease,
            previous_tag: tag.previous_tag,
            tasks: tasks(tag.tasks),
        }
    }
}

fn tasks(tasks: Vec<Task>) -> Vec<ReleaseTask> {
    tasks
        .into_iter()
        .map(|task| ReleaseTask {
            issue: task.issue,
            merge_revision: task.merge_revision,
            on_base: task.on_base,
        })
        .collect()
}

/// A tag's date as the runner reports it; one that does not read is shown
/// as unknown rather than failing the whole list.
fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}
