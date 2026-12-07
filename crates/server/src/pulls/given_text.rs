//! An agent giving the title and description of its task's pull request.

use crate::engine::Engine;
use crate::model::Issue;
use crate::services::IssueService;
use anyhow::{bail, Result};

/// GitHub refuses a longer pull request title.
const TITLE_MAX: usize = 256;
/// GitHub refuses a longer pull request description.
const DESCRIPTION_MAX: usize = 65536;

impl Engine {
    /// Records the title and/or description the task's pull request will
    /// carry exactly, and returns both as the task now holds them. Nothing is
    /// stored when either is refused.
    pub async fn describe_pull_request(
        &self,
        issue: &Issue,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<(Option<String>, Option<String>)> {
        if title.is_none() && description.is_none() {
            bail!("give a title, a description, or both");
        }
        if issue.repo_id.is_none() {
            bail!("this task has no repository, so there is no pull request to describe");
        }
        let title = title.map(checked_title).transpose()?;
        let description = description.map(checked_description).transpose()?;
        let issues = IssueService::new(&self.db);
        issues
            .set_pull_request_text(issue.id, title, description)
            .await?;
        let stored = issues.get(issue.id).await?;
        Ok((stored.pr_title, stored.pr_description))
    }
}

fn checked_title(title: &str) -> Result<&str> {
    let title = title.trim();
    if title.is_empty() {
        bail!("a pull request title cannot be empty");
    }
    if title.contains(['\n', '\r']) {
        bail!("a pull request title is one line; this one has a line break");
    }
    let length = title.chars().count();
    if length > TITLE_MAX {
        bail!("a pull request title is at most {TITLE_MAX} characters; this one has {length}");
    }
    Ok(title)
}

fn checked_description(description: &str) -> Result<&str> {
    let description = description.trim();
    if description.is_empty() {
        bail!("a pull request description cannot be empty");
    }
    let length = description.chars().count();
    if length > DESCRIPTION_MAX {
        bail!("a pull request description is at most {DESCRIPTION_MAX} characters; this one has {length}");
    }
    Ok(description)
}
