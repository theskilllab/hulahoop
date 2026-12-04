//! An agent naming the branch of its task's pull request.

use crate::branches;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueService, RepoService};
use anyhow::{bail, Result};
use uuid::Uuid;

impl Engine {
    /// Records `name` as the branch the task's pull request will be opened
    /// from, and returns it as stored. Refused when the name could not be a
    /// branch, or would put the work on a branch that is not the task's.
    pub async fn name_branch(&self, issue: &Issue, name: &str) -> Result<String> {
        let name = branches::chosen(name)?;
        if let Some(branch) = issue.pr_branch.as_deref() {
            bail!("this task's pull request is already open on `{branch}`, and its branch does not change");
        }
        let Some(repo_id) = issue.repo_id else {
            bail!("this task has no repository, so there is no branch to name");
        };
        let repo = RepoService::new(&self.db).get(repo_id).await?;
        if name == repo.base_bookmark {
            bail!("`{name}` is the branch pull requests are opened against; name another");
        }
        let issues = IssueService::new(&self.db);
        if let Some(key) = issues.branch_holder(repo_id, &name, issue.id).await? {
            bail!("`{name}` is the branch of {key}; name another");
        }
        if self.on_github(repo_id, &name).await {
            bail!("`{name}` is already a branch on GitHub; name another");
        }
        issues.set_branch_name(issue.id, &name).await?;
        Ok(name)
    }

    /// Whether GitHub already has the branch. A push to it could move work
    /// that is someone else's. When GitHub cannot be asked the answer is no:
    /// the push itself still refuses a branch it cannot fast-forward.
    async fn on_github(&self, repo_id: Uuid, name: &str) -> bool {
        let Ok(Some(repo)) = self.linked_repo(repo_id).await else {
            return false;
        };
        let Ok(Some(github)) = self.app_github(&repo.owner, &repo.name).await else {
            return false;
        };
        match github.branch_exists(&repo.owner, &repo.name, name).await {
            Ok(exists) => exists,
            Err(error) => {
                tracing::debug!(repo = %repo.full_name(), name, "could not tell whether the branch exists: {error:#}");
                false
            }
        }
    }
}
