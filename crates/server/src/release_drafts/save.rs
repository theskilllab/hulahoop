//! Saving, changing and deleting a draft, with every refusal a person reads.

use super::tag_name::{has_suffix, is_tag_name};
use super::{notes, NewRelease, ReleaseChange, ReleaseRead};
use crate::engine::Engine;
use crate::model::{Milestone, Repo};
use crate::pulls::LinkedRepo;
use crate::services::release_drafts::{Release, ReleaseDraftService, Saved};
use crate::services::releases::ReleaseHistoryService;
use crate::services::{
    IssueService, MemberService, MilestoneService, RepoService, RunnerJobService,
};
use anyhow::{bail, Result};
use chrono::Utc;
use serde_json::json;
use uuid::Uuid;

const MADE_FROM: &str = "a release is made from a milestone of the repository's project";

impl Engine {
    /// Store a new draft; its target is resolved through GitHub.
    pub async fn create_release(&self, by: Uuid, new: NewRelease) -> Result<ReleaseRead> {
        let (milestone, repo) = self
            .release_place(by, new.milestone_id, new.repo_id)
            .await?;
        let linked = Self::release_repo(&repo)?;
        let version = self.checked_version(&linked, &new.version, None).await?;
        let (target, target_commit) = self.resolve_target(&linked, &new.target).await?;
        let left_out = self
            .checked_left_out(milestone.workspace_id, new.left_out.unwrap_or_default())
            .await?;
        let now = Utc::now();
        let mut release = Release {
            id: Uuid::now_v7(),
            workspace_id: milestone.workspace_id,
            milestone_id: milestone.id,
            repo_id: repo.id,
            prerelease: new.prerelease.unwrap_or_else(|| has_suffix(&version)),
            version,
            name: given_name(new.name),
            target,
            target_commit,
            notes: None,
            created_by: Some(by),
            created_at: now,
            updated_at: now,
            publish_started_at: None,
            publish_error: None,
            published_at: None,
            published_by: None,
            github_release_id: None,
            github_url: None,
        };
        let derived = self.release_tasks(&repo, &release, &left_out).await?;
        if let Some(text) = new.notes {
            let shown = self.shown_notes(repo.id, &derived).await?.text;
            release.notes = notes::to_store(text, &derived.tasks, &shown);
        }
        let saved = ReleaseDraftService::new(&self.db)
            .insert(&release, &left_out)
            .await?;
        self.check_saved(saved, &linked, &release.version)?;
        if derived.problem.is_some() {
            self.queue_release_fetch(repo.id).await?;
        }
        self.read_release(release).await
    }

    /// Change a draft; a field left out keeps its value, and only a given
    /// target asks GitHub again.
    pub async fn update_release(
        &self,
        by: Uuid,
        id: Uuid,
        change: ReleaseChange,
    ) -> Result<ReleaseRead> {
        let mut release = self.editable_release(by, id).await?;
        let repo = RepoService::new(&self.db).get(release.repo_id).await?;
        let linked = Self::release_repo(&repo)?;
        if let Some(version) = &change.version {
            release.version = self.checked_version(&linked, version, Some(id)).await?;
        }
        let retargeted = change.target.is_some();
        if let Some(target) = &change.target {
            (release.target, release.target_commit) = self.resolve_target(&linked, target).await?;
        }
        if let Some(name) = change.name {
            release.name = given_name(Some(name));
        }
        release.prerelease = change.prerelease.unwrap_or(release.prerelease);
        let service = ReleaseDraftService::new(&self.db);
        let left_out = match change.left_out {
            Some(ids) => Some(self.checked_left_out(release.workspace_id, ids).await?),
            None => None,
        };
        if let Some(text) = change.notes {
            let marks = match &left_out {
                Some(marks) => marks.clone(),
                None => service.left_out(id).await?,
            };
            let derived = self.release_tasks(&repo, &release, &marks).await?;
            let shown = self.shown_notes(repo.id, &derived).await?.text;
            release.notes = notes::to_store(text, &derived.tasks, &shown);
        }
        release.updated_at = Utc::now();
        let saved = service.update(&release, left_out.as_deref()).await?;
        self.check_saved(saved, &linked, &release.version)?;
        let history = ReleaseHistoryService::new(&self.db);
        if retargeted && !history.holds(repo.id, &release.target_commit).await? {
            self.queue_release_fetch(repo.id).await?;
        }
        self.read_release(release).await
    }

    /// Delete a draft and its marks.
    pub async fn delete_release(&self, by: Uuid, id: Uuid) -> Result<()> {
        self.editable_release(by, id).await?;
        ReleaseDraftService::new(&self.db).delete(id).await
    }

    /// The milestone and repository of a new draft: the repository must be
    /// one of the milestone's project, and the caller a member.
    async fn release_place(
        &self,
        by: Uuid,
        milestone_id: Uuid,
        repo_id: Uuid,
    ) -> Result<(Milestone, Repo)> {
        let milestone = MilestoneService::new(&self.db).find(milestone_id).await?;
        let repo = RepoService::new(&self.db).find(repo_id).await?;
        let (Some(milestone), Some(repo)) = (milestone, repo) else {
            bail!(MADE_FROM);
        };
        if milestone.project_id != Some(repo.project_id) {
            bail!(MADE_FROM);
        }
        if !MemberService::new(&self.db)
            .is_member(milestone.workspace_id, by)
            .await?
        {
            bail!("you are not a member of this workspace");
        }
        Ok((milestone, repo))
    }

    /// A draft the caller may change: one no publish has touched.
    async fn editable_release(&self, by: Uuid, id: Uuid) -> Result<Release> {
        let found = ReleaseDraftService::new(&self.db).find(id).await?;
        let Some(release) = found else {
            bail!("no such release");
        };
        if !MemberService::new(&self.db)
            .is_member(release.workspace_id, by)
            .await?
        {
            bail!("no such release");
        }
        if !release.is_draft() {
            bail!("a published release cannot be changed");
        }
        if release.publish_started_at.is_some() {
            bail!("the last publish got no answer from GitHub; publish again to find out whether it was made");
        }
        Ok(release)
    }

    /// The trimmed version, refused when it cannot be a tag, is a tag
    /// already, or is another release of the repository.
    async fn checked_version(
        &self,
        repo: &LinkedRepo,
        version: &str,
        except: Option<Uuid>,
    ) -> Result<String> {
        let version = version.trim();
        if !is_tag_name(version) {
            bail!("`{version}` cannot be a tag name");
        }
        if ReleaseHistoryService::new(&self.db)
            .has_tag(repo.id, version)
            .await?
        {
            bail!("`{version}` is already a tag on {}", repo.full_name());
        }
        let taken = ReleaseDraftService::new(&self.db)
            .version_taken(repo.id, version, except)
            .await?;
        self.check_saved(
            if taken {
                Saved::VersionTaken
            } else {
                Saved::Done
            },
            repo,
            version,
        )?;
        Ok(version.to_string())
    }

    fn check_saved(&self, saved: Saved, repo: &LinkedRepo, version: &str) -> Result<()> {
        if saved == Saved::VersionTaken {
            bail!("{} already has a release {version}", repo.full_name());
        }
        Ok(())
    }

    /// The left-out tasks, each a task of the workspace, without repeats.
    async fn checked_left_out(&self, workspace: Uuid, ids: Vec<Uuid>) -> Result<Vec<Uuid>> {
        let issues = IssueService::new(&self.db);
        let mut kept = Vec::new();
        for id in ids {
            let found = issues.find(id).await?;
            if found.is_none_or(|issue| issue.workspace_id != workspace) {
                bail!("{id} is not a task of this workspace");
            }
            if !kept.contains(&id) {
                kept.push(id);
            }
        }
        Ok(kept)
    }

    /// The stored line lacks the commit a save resolved: fetch it, so the
    /// tasks become known without anyone asking.
    async fn queue_release_fetch(&self, repo_id: Uuid) -> Result<()> {
        RunnerJobService::new(&self.db)
            .queue(repo_id, None, "fetch", json!({}))
            .await?;
        Ok(())
    }
}

/// A blank name is no name: GitHub then shows the version.
fn given_name(name: Option<String>) -> Option<String> {
    name.map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}
