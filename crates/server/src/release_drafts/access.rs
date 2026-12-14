//! Whether the GitHub App may publish a release to a repository. Publishing
//! acts as the App, so the permission read is the App's installation grant,
//! never a person's token.

use crate::engine::Engine;
use crate::github::releases::installation_grants_at;
use crate::github::{http_client, level_rank, split_remote};
use crate::model::Repo;
use crate::services::{MemberService, ProjectService, RepoService};
use anyhow::{bail, Result};
use uuid::Uuid;

/// Whether a release may be published, and what is lacking when not.
#[derive(Debug, Clone)]
pub struct ReleaseAccess {
    pub can_publish: bool,
    /// The first thing the connection lacks, for a person to set up.
    pub missing: Option<String>,
}

impl Engine {
    /// "no such repository" for an unknown repository or a non-member.
    pub async fn release_access(&self, by: Uuid, repo_id: Uuid) -> Result<ReleaseAccess> {
        let Some(repo) = RepoService::new(&self.db).find(repo_id).await? else {
            bail!("no such repository");
        };
        let project = ProjectService::new(&self.db).get(repo.project_id).await?;
        if !MemberService::new(&self.db)
            .is_member(project.workspace_id, by)
            .await?
        {
            bail!("no such repository");
        }
        let missing = self.publish_missing(&repo).await?;
        Ok(ReleaseAccess {
            can_publish: missing.is_none(),
            missing,
        })
    }

    /// What the connection lacks on `repo`, in the order a person sets it up:
    /// the remote, the App, its installation, then its contents permission.
    pub(super) async fn publish_missing(&self, repo: &Repo) -> Result<Option<String>> {
        let Some((owner, name)) = repo.remote_url.as_deref().and_then(split_remote) else {
            return Ok(Some("GitHub remote".to_string()));
        };
        let Some(jwt) = self.github_token().await? else {
            return Ok(Some("GitHub connection".to_string()));
        };
        let grants =
            installation_grants_at(&http_client(), &self.github_api, &jwt, &owner, &name).await?;
        let Some(grants) = grants else {
            return Ok(Some(format!("Installation on {owner}/{name}")));
        };
        let contents = grants["contents"].as_str().unwrap_or_default();
        if level_rank(contents) < level_rank("write") {
            return Ok(Some("Contents write".to_string()));
        }
        Ok(None)
    }
}
