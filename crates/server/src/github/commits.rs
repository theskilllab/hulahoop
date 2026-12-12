//! Whether a GitHub repository has any commits at all.

use super::{Github, GithubError};
use anyhow::Result;

impl Github {
    /// Whether `owner/repo` has a commit. GitHub answers 409 for a repository
    /// with none; any other refusal is an error.
    pub async fn has_commits(&self, owner: &str, repo: &str) -> Result<bool> {
        let query = [("per_page", "1".to_string())];
        let path = format!("/repos/{owner}/{repo}/commits");
        match self.get(&path, &query).await {
            Ok(_) => Ok(true),
            Err(error) if GithubError::of(&error).and_then(|e| e.status) == Some(409) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
