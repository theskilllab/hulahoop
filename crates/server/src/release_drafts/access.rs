//! Whether the GitHub App may publish a release to a repository. Publishing
//! acts as the App, so the permission read is the App's installation grant,
//! never a person's token.

use crate::engine::Engine;
use crate::github::releases::installation_grants_at;
use crate::github::{http_client, level_rank};
use crate::model::Repo;
use crate::pulls::LinkedRepo;
use crate::services::{MemberService, ProjectService, RepoService};
use anyhow::{bail, Result};
use serde_json::Value;
use uuid::Uuid;

/// What publishing needs from the connection on one repository.
pub(super) struct Grant {
    pub repo: LinkedRepo,
    /// The App's JWT, to mint the publish token with.
    pub jwt: String,
    /// Whether the installation grants Workflows write, for a commit that
    /// changes a workflow file.
    pub workflows: bool,
}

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
        Ok(match self.publish_grant(&repo).await? {
            Ok(_) => ReleaseAccess {
                can_publish: true,
                missing: None,
            },
            Err(label) => ReleaseAccess {
                can_publish: false,
                missing: Some(label),
            },
        })
    }

    /// What the connection grants publishing on `repo`, or the first thing it
    /// lacks, in the order a person sets it up: the remote, the App, its
    /// installation, then its contents permission.
    pub(super) async fn publish_grant(&self, repo: &Repo) -> Result<Result<Grant, String>> {
        let Ok(linked) = Engine::release_repo(repo) else {
            return Ok(Err("GitHub remote".to_string()));
        };
        let Some(jwt) = self.github_token().await? else {
            return Ok(Err("GitHub connection".to_string()));
        };
        let (owner, name) = (&linked.owner, &linked.name);
        let grants =
            installation_grants_at(&http_client(), &self.github_api, &jwt, owner, name).await?;
        let Some(grants) = grants else {
            return Ok(Err(format!("Installation on {owner}/{name}")));
        };
        if !grants_write(&grants, "contents") {
            return Ok(Err("Contents write".to_string()));
        }
        Ok(Ok(Grant {
            workflows: grants_write(&grants, "workflows"),
            repo: linked,
            jwt,
        }))
    }
}

fn grants_write(grants: &Value, permission: &str) -> bool {
    level_rank(grants[permission].as_str().unwrap_or_default()) >= level_rank("write")
}
