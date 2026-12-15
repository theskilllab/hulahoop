//! What GitHub says about a release's target before anything is published.

use super::{Github, GithubError};
use anyhow::{bail, Context, Result};
use reqwest::{Client, StatusCode};
use serde_json::Value;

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

/// GET {base}/repos/{owner}/{repo}/installation with the App's JWT: the
/// installation's `permissions` object; None on 404; any other refusal or an
/// unreachable GitHub is an error.
pub async fn installation_grants_at(
    http: &Client,
    base: &str,
    jwt: &str,
    owner: &str,
    repo: &str,
) -> Result<Option<Value>> {
    let base = base.trim_end_matches('/');
    let response = http
        .get(format!("{base}/repos/{owner}/{repo}/installation"))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(jwt)
        .send()
        .await
        .context("asking GitHub for the installation that covers this repository")?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "GitHub would not show the installation on {owner}/{repo} ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    Ok(Some(body["permissions"].clone()))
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
