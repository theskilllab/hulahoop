//! Whether a pull request merged, and into what, as GitHub says now.
//!
//! The revision a merge produced is a fact GitHub holds; asking the person who
//! moved the task to paste it back invites a typo and a record that lies.

use super::LinkedRepo;
use crate::engine::Engine;
use crate::github::MergeState;
use anyhow::{anyhow, Result};
use serde_json::Value;
use uuid::Uuid;

impl Engine {
    /// Reads pull request `number` of repository `repo_id` from GitHub, with
    /// the person's token or else the App, never from the cache.
    pub(crate) async fn pull_merge_state(&self, repo_id: Uuid, number: i64) -> Result<MergeState> {
        let repo: LinkedRepo = self
            .linked_repo(repo_id)
            .await?
            .ok_or_else(|| anyhow!("the task's repository has no GitHub remote to ask"))?;
        let pull = self
            .read_github(&repo, |github| {
                let (owner, name) = (repo.owner.clone(), repo.name.clone());
                async move { github.pull(&owner, &name, number).await }
            })
            .await?;
        Ok(merge_state(&pull))
    }
}

fn merge_state(pull: &Value) -> MergeState {
    MergeState {
        merged: pull["merged"].as_bool().unwrap_or(false),
        merge_commit_sha: pull["merge_commit_sha"]
            .as_str()
            .filter(|sha| sha.len() >= 7)
            .map(str::to_string),
        merged_at: pull["merged_at"].as_str().map(str::to_string),
        state: pull["state"].as_str().unwrap_or("unknown").to_string(),
    }
}
