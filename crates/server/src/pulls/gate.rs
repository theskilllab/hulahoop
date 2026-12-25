//! Which review and merge buttons a person gets on a pull request, and why not.

use serde_json::Value;

use super::conflict_check::checking_reason;
use super::{
    CiState, LinkedRepo, MergeMethod, MergeableState, PullRequest, ReviewState, NO_TOKEN_REASON,
    OWN_PULL_REASON,
};

/// The review gate of one pull request, with the reason when a button is off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    pub can_review: bool,
    pub review_blocked_reason: Option<String>,
    /// An approval is also held while the conflict check is open, so nobody
    /// approves what may turn out to conflict; a change request is not.
    pub can_approve: bool,
    pub approve_blocked_reason: Option<String>,
    pub can_merge: bool,
    pub merge_blocked_reason: Option<String>,
}

/// Which buttons a person gets on a pull request. Pure, so the rules read as a
/// list: no token, then the pull request's own state, then conflicts, then
/// reviews, then CI.
///
/// A conflict with the base branch comes before reviews and CI: no approval or
/// green build lets it merge, and it is the one thing the person has to go and
/// fix themselves. `pull.mergeable` is GitHub's own conflict check; unknown
/// (still computing) and unconfirmed do not block, and GitHub refuses the
/// merge if it must. A check opened by a merge and not answered yet blocks.
/// `task` is why the linked task is not ready to merge, if it is not.
pub fn gate(
    login: Option<&str>,
    pull: &PullRequest,
    methods: &[MergeMethod],
    task: Option<&str>,
) -> Gate {
    let closed_reason = if pull.merged {
        Some("This pull request is already merged")
    } else if pull.state != "open" {
        Some("This pull request is closed")
    } else {
        None
    };

    let review_blocked = match login {
        None => Some(NO_TOKEN_REASON),
        Some(_) if closed_reason.is_some() => closed_reason,
        Some(me) if me.eq_ignore_ascii_case(&pull.author_login) => Some(OWN_PULL_REASON),
        Some(_) => None,
    };
    // GitHub never lets an author approve their own pull request, so waiting
    // for that approval would lock them out of merging it for good. Their own
    // pull request merges on CI alone; a branch rule that wants a reviewer is
    // still enforced by GitHub when the merge is sent.
    let own = login.is_some_and(|me| me.eq_ignore_ascii_case(&pull.author_login));

    let merge_blocked = if login.is_none() {
        Some(NO_TOKEN_REASON.to_string())
    } else if let Some(reason) = closed_reason {
        Some(reason.to_string())
    } else if let Some(reason) = task {
        Some(reason.to_string())
    } else if pull.draft {
        Some("This pull request is still a draft".to_string())
    } else if pull.mergeable == MergeableState::Conflicting {
        Some(format!(
            "This branch has conflicts with {}; resolve them before merging",
            pull.base_ref
        ))
    } else if pull.mergeable == MergeableState::Checking {
        Some(checking_reason(&pull.base_ref))
    } else if pull.review_state == ReviewState::ChangesRequested {
        Some("Changes were requested; it needs an approving review first".to_string())
    } else if pull.review_state != ReviewState::Approved && !own {
        Some("Waiting for an approving review".to_string())
    } else if pull.ci_state == CiState::Failing {
        Some("CI is failing".to_string())
    } else if pull.ci_state == CiState::Running {
        Some("CI is still running".to_string())
    } else if methods.is_empty() {
        Some("The repository allows no merge method".to_string())
    } else {
        None
    };

    let approve_blocked = match review_blocked {
        Some(reason) => Some(reason.to_string()),
        None if pull.mergeable == MergeableState::Checking => Some(checking_reason(&pull.base_ref)),
        None => None,
    };

    Gate {
        can_review: review_blocked.is_none(),
        review_blocked_reason: review_blocked.map(str::to_string),
        can_approve: approve_blocked.is_none(),
        approve_blocked_reason: approve_blocked,
        can_merge: merge_blocked.is_none(),
        merge_blocked_reason: merge_blocked,
    }
}

/// Whether a pull request's branch lives in the linked repository itself.
/// A fork's branch, or one whose fork is gone (`head.repo` is null), does not.
pub(super) fn same_repository(repo: &LinkedRepo, pull: &Value) -> bool {
    pull["head"]["repo"]["full_name"]
        .as_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(&repo.full_name()))
}
