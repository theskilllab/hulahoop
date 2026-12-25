//! A cached row as the pull request the app shows, and a repository linked on GitHub.

use super::conflict_check::shown;
use super::upkeep::offered;
use super::{CiState, MergeableState, PullRequest, ReviewState, NO_TOKEN_REASON};
use crate::services::pull_requests::CachedPull;
use async_graphql::ID;
use chrono::Utc;
use uuid::Uuid;

impl CachedPull {
    /// `bot` is the login the App's own pull requests carry (`slug[bot]`).
    pub(super) fn into_pull(self, me: Option<&str>, bot: Option<&str>) -> PullRequest {
        let requested: Vec<String> =
            serde_json::from_str(&self.requested_reviewers).unwrap_or_default();
        let review_requested_from_me = me
            .map(|me| requested.iter().any(|login| login.eq_ignore_ascii_case(me)))
            .unwrap_or(false);
        let ci_state = CiState::parse(&self.ci_state);
        let (can_rerun_checks, can_update_branch) =
            offered(self.state == "open", self.merged, ci_state, self.behind_by);
        PullRequest {
            id: ID(format!("{}#{}", self.repo_id, self.number)),
            repo_id: self.repo_id,
            repo_name: self.repo_name,
            number: self.number,
            title: self.title,
            url: self.url,
            state: self.state,
            draft: self.draft,
            merged: self.merged,
            by_agent: bot.is_some_and(|bot| bot.eq_ignore_ascii_case(&self.author_login))
                || self.issue_id.is_some(),
            author_login: self.author_login,
            author_avatar_url: self.author_avatar_url,
            head_ref: self.head_ref,
            head_sha: self.head_sha,
            base_ref: self.base_ref,
            additions: self.additions,
            deletions: self.deletions,
            changed_files: self.changed_files,
            review_state: ReviewState::parse(&self.review_state),
            changes_requested: self.changes_requested,
            review_requested_from_me,
            ci_state,
            mergeable: shown(
                MergeableState::parse(self.mergeable.as_deref()),
                self.conflict_check_since,
                self.conflict_check_asks,
                Utc::now(),
            ),
            behind_by: self.behind_by,
            can_rerun_checks,
            can_update_branch,
            upkeep_blocked_reason: me.is_none().then(|| NO_TOKEN_REASON.to_string()),
            created_at: self.created_at,
            updated_at: self.updated_at,
            merged_at: self.merged_at,
            issue_id: self.issue_id,
        }
    }
}

/// A repository linked to a project that lives on GitHub.
#[derive(Debug, Clone)]
pub(crate) struct LinkedRepo {
    pub(crate) id: Uuid,
    pub(crate) owner: String,
    pub(crate) name: String,
}

impl LinkedRepo {
    pub(crate) fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}
