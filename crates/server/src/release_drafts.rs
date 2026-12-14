//! A release draft stored in Hulahoop: one milestone, one repository with a
//! GitHub remote, a target resolved to a commit when it is saved, and notes
//! derived from the commit's finished tasks until a person edits them.

use crate::engine::Engine;
use crate::model::{Issue, Repo};
use crate::services::release_drafts::{Release, ReleaseDraftService};
use crate::services::releases::{ReleaseHistoryService, ReleaseService, ReleaseTask};
use crate::services::{MemberService, MilestoneService, RepoService};
use anyhow::{bail, Result};
use uuid::Uuid;

mod access;
mod ci;
mod notes;
mod save;
mod tag_name;
mod target;

#[cfg(test)]
pub(crate) mod tests;

pub use access::ReleaseAccess;
pub use ci::ReleaseCi;

/// A new draft as a person writes it.
#[derive(Debug, Clone, Default)]
pub struct NewRelease {
    pub milestone_id: Uuid,
    pub repo_id: Uuid,
    pub version: String,
    pub name: Option<String>,
    pub target: String,
    pub notes: Option<String>,
    /// Left out: on when the version has a suffix.
    pub prerelease: Option<bool>,
    pub left_out: Option<Vec<Uuid>>,
}

/// A change to a draft; a field left out keeps its value.
#[derive(Debug, Clone, Default)]
pub struct ReleaseChange {
    pub version: Option<String>,
    pub name: Option<String>,
    pub target: Option<String>,
    pub notes: Option<String>,
    pub prerelease: Option<bool>,
    pub left_out: Option<Vec<Uuid>>,
}

/// A stored release with what is derived from it on read.
#[derive(Debug, Clone)]
pub struct ReleaseRead {
    pub release: Release,
    pub repo: Repo,
    pub tasks: Vec<DraftTask>,
    /// Why the task list is empty, when the stored line lacks the commit.
    pub tasks_problem: Option<String>,
    /// The stored notes, or the prefill when none are stored.
    pub notes: String,
    pub notes_edited: bool,
}

/// A finished task of a release, and whether its notes leave it out.
#[derive(Debug, Clone)]
pub struct DraftTask {
    pub issue: Issue,
    pub left_out: bool,
}

/// The tasks at a commit, or why they are not known yet.
pub(crate) struct Derived {
    pub tasks: Vec<DraftTask>,
    pub problem: Option<String>,
}

/// The notes a new release holding `tasks` starts with, `left_out` aside:
/// the same text a saved draft is prefilled with.
pub fn preview_notes(tasks: &[ReleaseTask], left_out: &[Uuid]) -> String {
    let tasks: Vec<DraftTask> = tasks
        .iter()
        .map(|task| DraftTask {
            issue: task.issue.clone(),
            left_out: left_out.contains(&task.issue.id),
        })
        .collect();
    notes::prefill(&tasks)
}

impl Engine {
    /// One release, for a member of its workspace; `None` otherwise.
    pub async fn release(&self, by: Uuid, id: Uuid) -> Result<Option<ReleaseRead>> {
        let Some(release) = ReleaseDraftService::new(&self.db).find(id).await? else {
            return Ok(None);
        };
        if !MemberService::new(&self.db)
            .is_member(release.workspace_id, by)
            .await?
        {
            return Ok(None);
        }
        Ok(Some(self.read_release(release).await?))
    }

    /// A milestone's releases, newest first.
    pub async fn releases_of_milestone(
        &self,
        by: Uuid,
        milestone_id: Uuid,
    ) -> Result<Vec<ReleaseRead>> {
        let Some(milestone) = MilestoneService::new(&self.db).find(milestone_id).await? else {
            return Ok(Vec::new());
        };
        if !MemberService::new(&self.db)
            .is_member(milestone.workspace_id, by)
            .await?
        {
            bail!("you are not a member of this workspace");
        }
        let mut read = Vec::new();
        for release in ReleaseDraftService::new(&self.db)
            .of_milestone(milestone_id)
            .await?
        {
            read.push(self.read_release(release).await?);
        }
        Ok(read)
    }

    pub(crate) async fn read_release(&self, release: Release) -> Result<ReleaseRead> {
        let repo = RepoService::new(&self.db).get(release.repo_id).await?;
        let left_out = ReleaseDraftService::new(&self.db)
            .left_out(release.id)
            .await?;
        let derived = self.release_tasks(&repo, &release, &left_out).await?;
        let (notes, notes_edited) = match &release.notes {
            Some(text) => (text.clone(), true),
            None => (notes::prefill(&derived.tasks), false),
        };
        Ok(ReleaseRead {
            release,
            repo,
            tasks: derived.tasks,
            tasks_problem: derived.problem,
            notes,
            notes_edited,
        })
    }

    /// The finished tasks at the release's commit, each with its mark.
    pub(crate) async fn release_tasks(
        &self,
        repo: &Repo,
        release: &Release,
        left_out: &[Uuid],
    ) -> Result<Derived> {
        let commit = &release.target_commit;
        if !ReleaseHistoryService::new(&self.db)
            .holds(repo.id, commit)
            .await?
        {
            let short: String = commit.chars().take(7).collect();
            let base = &repo.base_bookmark;
            return Ok(Derived {
                tasks: Vec::new(),
                problem: Some(format!("`{short}` is not on `{base}` as Hulahoop last fetched it, so its tasks are not known yet")),
            });
        }
        let preview = ReleaseService::new(&self.db)
            .preview(repo.id, Some(commit), release.prerelease)
            .await?;
        let tasks = preview
            .tasks
            .into_iter()
            .map(|task| DraftTask {
                left_out: left_out.contains(&task.issue.id),
                issue: task.issue,
            })
            .collect();
        Ok(Derived {
            tasks,
            problem: None,
        })
    }
}
