//! What GitHub says about a release's target before anything is published,
//! and the reads and the one write that publishing makes.

use super::{Github, GithubError, TokenScope};
use anyhow::{bail, Context, Result};
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};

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

    /// The commit the tag `tag` points at, through an annotated tag when it
    /// is one; `None` when there is no such tag.
    pub async fn tag_commit(&self, owner: &str, repo: &str, tag: &str) -> Result<Option<String>> {
        let path = format!("/repos/{owner}/{repo}/git/ref/tags/{}", path_safe(tag));
        let Some(found) = none_on_404(self.get(&path, &[]).await)? else {
            return Ok(None);
        };
        let object = &found["object"];
        let sha = object["sha"]
            .as_str()
            .context("GitHub's answer about the tag carried no sha")?;
        if object["type"].as_str() != Some("tag") {
            return Ok(Some(sha.to_string()));
        }
        let annotated = self
            .get(&format!("/repos/{owner}/{repo}/git/tags/{sha}"), &[])
            .await?;
        annotated["object"]["sha"]
            .as_str()
            .map(|sha| Some(sha.to_string()))
            .context("GitHub's answer about the annotated tag carried no sha")
    }

    /// The release page on the tag `tag`; `None` when the tag has none.
    pub async fn release_by_tag(
        &self,
        owner: &str,
        repo: &str,
        tag: &str,
    ) -> Result<Option<Value>> {
        let path = format!("/repos/{owner}/{repo}/releases/tags/{}", path_safe(tag));
        none_on_404(self.get(&path, &[]).await)
    }

    /// Creates a release page, and its tag when the tag is not there yet.
    pub async fn create_release(&self, owner: &str, repo: &str, body: &Value) -> Result<Value> {
        let path = format!("/repos/{owner}/{repo}/releases");
        self.send(Method::POST, &path, &[], Some(body)).await
    }
}

impl TokenScope {
    /// contents write + metadata read, and workflows write when `workflows`.
    /// Never the installation's full grant: publishing needs no more.
    pub fn release(workflows: bool) -> Self {
        let mut permissions = json!({ "contents": "write", "metadata": "read" });
        if workflows {
            permissions["workflows"] = json!("write");
        }
        Self { permissions }
    }
}

fn none_on_404(result: Result<Value>) -> Result<Option<Value>> {
    match result {
        Ok(found) => Ok(Some(found)),
        Err(error) if GithubError::of(&error).and_then(|e| e.status) == Some(404) => Ok(None),
        Err(error) => Err(error),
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
