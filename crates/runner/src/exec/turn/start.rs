//! Where a turn starts: the head the server named, unless GitHub's copy of
//! the task's pull request branch holds commits on top of it.

use super::*;

/// Where a turn starts, and whether that is the pull request's branch rather
/// than the head the server named.
pub(super) struct Start {
    /// The revision the checkout is put on, and the turn's diff base.
    pub revision: String,
    /// Whether `revision` came from GitHub's copy of the branch.
    pub from_pull_request: bool,
}

/// The line a turn's log gets when it starts from the pull request's branch.
pub(super) const UPDATED_NOTE: &str =
    "Starting from the pull request's branch: it was updated on GitHub since the last turn.";

/// Where the turn whose spec is `spec` starts, given the revision the mirror
/// resolved for it. The caller holds the mirror lock.
pub(super) fn of_turn(mirror: &Vcs, spec: &Value, resolved: String) -> Start {
    match adopted(mirror, spec, &resolved) {
        Some(revision) => Start {
            revision,
            from_pull_request: true,
        },
        None => Start {
            revision: resolved,
            from_pull_request: false,
        },
    }
}

/// GitHub's commit on the pull request's branch, when the turn starts from a
/// head Hulahoop keeps and that commit holds it. A turn started from the
/// repository's base is left there: that base is usually an ancestor of the
/// branch with no update on GitHub at all.
fn adopted(mirror: &Vcs, spec: &Value, resolved: &str) -> Option<String> {
    let branch = spec["pr_branch"].as_str().filter(|b| !b.is_empty())?;
    if spec["base_bookmark"] == spec["repo_base_bookmark"] {
        return None;
    }
    mirror.published_ahead(branch, resolved)
}

#[cfg(test)]
mod tests;
