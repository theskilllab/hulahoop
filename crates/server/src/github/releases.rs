//! What GitHub says about a release's target before anything is published.

use super::{Github, GithubError};
use anyhow::{Context, Result};

impl Github {
    /// The commit `reference` (a branch, tag or commit) names in
    /// `owner/repo`; `None` when GitHub knows no such reference (404 or 422).
    pub async fn commit_sha(
        &self,
        owner: &str,
        repo: &str,
        reference: &str,
    ) -> Result<Option<String>> {
        let path = format!("/repos/{owner}/{repo}/commits/{}", path_safe(reference));
        match self.get(&path, &[]).await {
            Ok(body) => body["sha"]
                .as_str()
                .map(|sha| Some(sha.to_string()))
                .context("GitHub's answer about the commit carried no sha"),
            Err(error)
                if matches!(
                    GithubError::of(&error).and_then(|e| e.status),
                    Some(404 | 422)
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

/// `reference` with every byte a branch name rarely holds percent-encoded,
/// so it stays one part of the path.
fn path_safe(reference: &str) -> String {
    reference
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' | b'+' => {
                (byte as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}
