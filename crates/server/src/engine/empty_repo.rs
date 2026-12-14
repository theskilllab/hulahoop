//! What follows a finished fetch: the base it found, whether that base has
//! any files, the first description and the onboarding task. A repository
//! whose base has no files has nothing to onboard yet; its onboarding task is
//! filed by the first fetch that finds files.

use super::Engine;
use crate::services::RepoService;
use anyhow::Result;
use serde_json::Value;
use uuid::Uuid;

impl Engine {
    /// Records the fetch the runner reported in `payload`. A fetch that found
    /// no base records nothing.
    pub(super) async fn after_fetch(&self, repo_id: Uuid, payload: &Value) -> Result<()> {
        let Some(revision) = payload["base_revision"].as_str() else {
            return Ok(());
        };
        // A fetch never moves the base back. A remote that is behind the base
        // the runner compared with keeps it, and so does a base that changed
        // while the fetch ran (a landing recorded in between): the fetch only
        // knew the older one.
        let behind = payload["behind"].as_bool().unwrap_or(false);
        let compared_with = payload["compared_with"].as_str().unwrap_or_default();
        // An older runner does not say; its fetch is one with files.
        let empty = payload["empty"].as_bool().unwrap_or(false);
        let repos = RepoService::new(&self.db);
        repos
            .record_fetch(repo_id, behind, compared_with, revision)
            .await?;
        repos.set_base_empty(repo_id, empty).await?;
        self.seed_description(repo_id, payload["readme_line"].as_str())
            .await?;
        self.record_history(repo_id, payload).await?;
        if empty {
            return Ok(());
        }
        if let Err(error) = self.ensure_onboarding(repo_id).await {
            tracing::warn!(repo = %repo_id, "onboarding the repository: {error:#}");
        }
        Ok(())
    }
}
