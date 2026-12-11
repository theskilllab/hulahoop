//! A push that keeps what GitHub's copy of the branch gained: a person who
//! pressed "Update branch" there added commits on top of the head
//! Hulahoop keeps, and a forced push of that head would remove them.

use super::*;

/// One push of a task's head to its branch.
pub(super) struct Push<'a> {
    pub token: &'a str,
    pub owner: &'a str,
    pub repo: &'a str,
    pub head: &'a str,
    pub branch: &'a str,
    /// Whether the pull request exists already, so the branch may be rewritten.
    pub existing: bool,
}

/// Pushes the head, unless the pull request exists and GitHub's copy of its
/// branch holds commits on top of that head. Whether it pushed.
pub(super) fn push_keeping_published(repo_path: &Path, push: &Push<'_>) -> Result<bool> {
    if push.existing
        && Vcs::detect(repo_path)?
            .published_ahead(push.branch, push.head)
            .is_some()
    {
        tracing::info!(
            branch = push.branch,
            "the pull request's branch is ahead of the head; not pushing"
        );
        return Ok(false);
    }
    push_commit(
        repo_path,
        push.token,
        push.owner,
        push.repo,
        push.head,
        push.branch,
        push.existing,
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests;
