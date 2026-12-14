//! A release's repository on GitHub and the commit its target means there.

use crate::engine::Engine;
use crate::github::split_remote;
use crate::model::Repo;
use crate::pulls::LinkedRepo;
use anyhow::{bail, Result};

impl Engine {
    /// The repository on GitHub; a release is published there, so one
    /// without a GitHub remote is refused.
    pub(super) fn release_repo(repo: &Repo) -> Result<LinkedRepo> {
        match repo.remote_url.as_deref().and_then(split_remote) {
            Some((owner, name)) => Ok(LinkedRepo {
                id: repo.id,
                owner,
                name,
            }),
            None => bail!(
                "{} has no GitHub remote, so a release cannot be published from it",
                repo.name
            ),
        }
    }

    /// The trimmed target and the commit GitHub says it means now. A draft is
    /// never stored without its commit, so an unreachable GitHub refuses.
    pub(super) async fn resolve_target(
        &self,
        repo: &LinkedRepo,
        target: &str,
    ) -> Result<(String, String)> {
        let target = target.trim();
        if target.is_empty() {
            bail!("a release needs a target: a branch or a commit");
        }
        let unknown = || {
            format!(
                "GitHub knows no branch or commit `{target}` in {}",
                repo.full_name()
            )
        };
        // No git reference holds `..`, and in a path it would climb out of
        // the commits endpoint.
        if target.contains("..") {
            bail!(unknown());
        }
        let sha = self
            .read_github(repo, |github| {
                let (owner, name, reference) =
                    (repo.owner.clone(), repo.name.clone(), target.to_string());
                async move { github.commit_sha(&owner, &name, &reference).await }
            })
            .await?;
        match sha {
            Some(sha) => Ok((target.to_string(), sha)),
            None => bail!(unknown()),
        }
    }
}
