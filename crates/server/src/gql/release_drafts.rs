//! Releases stored in Hulahoop through GraphQL: a milestone's list, one
//! release, and saving, changing, deleting and publishing a draft. Each call
//! goes through the engine method its person tool calls, with the same
//! refusals; publishing has no person tool.

use super::release_notes::ReleaseNotesWriting;
use super::{engine, signed_in};
use crate::model::{Issue, Repo};
use crate::pulls::CiState;
use crate::release_drafts::{
    DraftTask, NewRelease, ReleaseAccess, ReleaseChange, ReleaseCi, ReleaseRead,
};
use async_graphql::{Context, Enum, InputObject, Object, Result, ID};
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// Whether a release is still a draft.
#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseStatus {
    Draft,
    Published,
}

#[Object(name = "Release")]
impl ReleaseRead {
    async fn id(&self) -> ID {
        ID(self.release.id.to_string())
    }
    async fn milestone_id(&self) -> ID {
        ID(self.release.milestone_id.to_string())
    }
    async fn repo(&self) -> &Repo {
        &self.repo
    }
    /// The tag name.
    async fn version(&self) -> &str {
        &self.release.version
    }
    /// Null: GitHub shows the version.
    async fn name(&self) -> Option<&str> {
        self.release.name.as_deref()
    }
    /// What was typed: a branch or a commit.
    async fn target(&self) -> &str {
        &self.release.target
    }
    /// The commit the target meant when it was last saved.
    async fn target_commit(&self) -> &str {
        &self.release.target_commit
    }
    /// The stored notes, or the notes worked out from the tasks when none
    /// are stored: the written text for them, or one line per task.
    async fn notes(&self) -> &str {
        &self.notes
    }
    async fn notes_edited(&self) -> bool {
        self.notes_edited
    }
    /// Where the writing of the notes for the ticked tasks stands, also
    /// when the notes are edited, so the person can have them replaced.
    async fn notes_writing(&self) -> ReleaseNotesWriting {
        self.notes_writing.clone().into()
    }
    async fn prerelease(&self) -> bool {
        self.release.prerelease
    }
    async fn status(&self) -> ReleaseStatus {
        match self.release.is_draft() {
            true => ReleaseStatus::Draft,
            false => ReleaseStatus::Published,
        }
    }
    /// The finished tasks at the commit, in HUL-184's order.
    async fn tasks(&self) -> &[DraftTask] {
        &self.tasks
    }
    /// Why `tasks` is empty, while the stored line lacks the commit.
    async fn tasks_problem(&self) -> Option<&str> {
        self.tasks_problem.as_deref()
    }
    /// Why the last publish left it a draft.
    async fn publish_error(&self) -> Option<&str> {
        self.release.publish_error.as_deref()
    }
    /// A publish was started and GitHub's answer never came.
    async fn publish_unanswered(&self) -> bool {
        self.release.publish_started_at.is_some()
    }
    async fn published_at(&self) -> Option<DateTime<Utc>> {
        self.release.published_at
    }
    async fn github_url(&self) -> Option<&str> {
        self.release.github_url.as_deref()
    }
    async fn created_at(&self) -> DateTime<Utc> {
        self.release.created_at
    }
    async fn updated_at(&self) -> DateTime<Utc> {
        self.release.updated_at
    }
    /// The checks on the commit as GitHub reports them now; asked only when
    /// selected, and never a reason to refuse publishing.
    async fn ci(&self, ctx: &Context<'_>) -> ReleaseCi {
        engine(ctx).release_ci(self).await
    }
}

#[Object(name = "ReleaseCi")]
impl ReleaseCi {
    async fn state(&self) -> CiState {
        self.state
    }
    /// The first check that failed, while the state is failing.
    async fn failed_check(&self) -> Option<&str> {
        self.failed_check.as_deref()
    }
    /// Why GitHub's answer is missing; the state is then `NONE`.
    async fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }
}

#[Object(name = "ReleaseAccess")]
impl ReleaseAccess {
    async fn can_publish(&self) -> bool {
        self.can_publish
    }
    /// The first thing the GitHub connection lacks, for a person to set up.
    async fn missing(&self) -> Option<&str> {
        self.missing.as_deref()
    }
}

#[Object(name = "ReleaseDraftTask")]
impl DraftTask {
    async fn issue(&self) -> &Issue {
        &self.issue
    }
    async fn pr_number(&self) -> Option<i64> {
        self.issue.pr_number
    }
    /// Whether the notes leave the task out.
    async fn left_out(&self) -> bool {
        self.left_out
    }
}

/// A new draft.
#[derive(InputObject)]
#[graphql(name = "NewRelease")]
pub struct NewReleaseInput {
    milestone_id: ID,
    repo_id: ID,
    version: String,
    name: Option<String>,
    target: String,
    notes: Option<String>,
    prerelease: Option<bool>,
    left_out: Option<Vec<ID>>,
}

/// A change to a draft; a field left out keeps its value.
#[derive(InputObject)]
#[graphql(name = "ReleaseChange")]
pub struct ReleaseChangeInput {
    version: Option<String>,
    name: Option<String>,
    target: Option<String>,
    notes: Option<String>,
    prerelease: Option<bool>,
    left_out: Option<Vec<ID>>,
}

/// `Query.releases`: newest first.
pub(super) async fn list(ctx: &Context<'_>, milestone_id: ID) -> Result<Vec<ReleaseRead>> {
    let Some(milestone) = uuid(&milestone_id) else {
        return Ok(Vec::new());
    };
    Ok(engine(ctx)
        .releases_of_milestone(signed_in(ctx)?, milestone)
        .await?)
}

/// `Query.release`: null for an unknown id.
pub(super) async fn one(ctx: &Context<'_>, id: ID) -> Result<Option<ReleaseRead>> {
    let Some(id) = uuid(&id) else {
        return Ok(None);
    };
    Ok(engine(ctx).release(signed_in(ctx)?, id).await?)
}

/// `Query.releaseAccess`: whether the GitHub App may publish to the
/// repository.
pub(super) async fn access(ctx: &Context<'_>, repo_id: ID) -> Result<ReleaseAccess> {
    let by = signed_in(ctx)?;
    let repo_id = uuid(&repo_id).ok_or("no such repository")?;
    Ok(engine(ctx).release_access(by, repo_id).await?)
}

pub(super) async fn create(ctx: &Context<'_>, input: NewReleaseInput) -> Result<ReleaseRead> {
    let made_from = "a release is made from a milestone of the repository's project";
    let (Some(milestone_id), Some(repo_id)) = (uuid(&input.milestone_id), uuid(&input.repo_id))
    else {
        return Err(made_from.into());
    };
    let new = NewRelease {
        milestone_id,
        repo_id,
        version: input.version,
        name: input.name,
        target: input.target,
        notes: input.notes,
        prerelease: input.prerelease,
        left_out: input.left_out.map(|ids| tasks(&ids)).transpose()?,
    };
    Ok(engine(ctx).create_release(signed_in(ctx)?, new).await?)
}

pub(super) async fn update(
    ctx: &Context<'_>,
    id: ID,
    input: ReleaseChangeInput,
) -> Result<ReleaseRead> {
    let id = uuid(&id).ok_or("no such release")?;
    let change = ReleaseChange {
        version: input.version,
        name: input.name,
        target: input.target,
        notes: input.notes,
        prerelease: input.prerelease,
        left_out: input.left_out.map(|ids| tasks(&ids)).transpose()?,
    };
    Ok(engine(ctx)
        .update_release(signed_in(ctx)?, id, change)
        .await?)
}

pub(super) async fn delete(ctx: &Context<'_>, id: ID) -> Result<bool> {
    let id = uuid(&id).ok_or("no such release")?;
    engine(ctx).delete_release(signed_in(ctx)?, id).await?;
    Ok(true)
}

pub(super) async fn publish(ctx: &Context<'_>, id: ID) -> Result<ReleaseRead> {
    let id = uuid(&id).ok_or("no such release")?;
    Ok(engine(ctx).publish_release(signed_in(ctx)?, id).await?)
}

fn uuid(id: &ID) -> Option<Uuid> {
    Uuid::try_parse(id.trim()).ok()
}

/// Task ids as a release's `leftOut` takes them.
pub(super) fn tasks(ids: &[ID]) -> Result<Vec<Uuid>> {
    ids.iter()
        .map(|id| {
            uuid(id)
                .ok_or_else(|| format!("{} is not a task of this workspace", id.as_str()).into())
        })
        .collect()
}
