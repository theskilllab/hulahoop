//! What GitHub's JSON means: the review state, who to ask again, the CI state, and the time and text helpers.

use super::{CiState, ReviewState};
use chrono::{DateTime, Utc};
use hulahoop_core::checks::is_failing_conclusion;
use serde_json::Value;
use std::collections::HashMap;

/// The review state GitHub shows: each reviewer counts with their latest
/// review that said something (a plain comment changes nothing), and one
/// request for changes outweighs any number of approvals.
///
/// A request for changes made on an older commit than the head is answered:
/// the author pushed since, so the pull request waits on its reviewer again.
pub fn review_state(pull: &Value, reviews: &[Value]) -> ReviewState {
    review(pull, reviews).state
}

/// What a pull request's reviews add up to, and how many times somebody sent
/// it back. `changes_requested` is `None` when the reviews were not read, so
/// the cached count stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Review {
    pub state: ReviewState,
    pub changes_requested: Option<i64>,
}

impl From<ReviewState> for Review {
    fn from(state: ReviewState) -> Self {
        Self {
            state,
            changes_requested: None,
        }
    }
}

/// [`review_state`] together with the number of requests for changes. A
/// dismissed request is withdrawn, and GitHub reports it as `DISMISSED`, so
/// it is not counted.
pub fn review(pull: &Value, reviews: &[Value]) -> Review {
    let changes_requested = reviews
        .iter()
        .filter(|review| review["state"].as_str() == Some("CHANGES_REQUESTED"))
        .count() as i64;
    let state = if is_merged(pull) {
        ReviewState::Merged
    } else if pull["state"].as_str() == Some("closed") {
        ReviewState::Closed
    } else if pull["draft"].as_bool() == Some(true) {
        ReviewState::Draft
    } else {
        let latest = latest_reviews(reviews);
        let head = pull["head"]["sha"].as_str().filter(|sha| !sha.is_empty());
        let answered = |review: &Value| {
            head.zip(review["commit_id"].as_str())
                .is_some_and(|(head, commit)| head != commit)
        };
        let asked = latest
            .values()
            .filter(|review| review["state"] == "CHANGES_REQUESTED");
        if asked.clone().any(|review| !answered(review)) {
            ReviewState::ChangesRequested
        } else if asked.count() > 0 {
            ReviewState::ReviewRequested
        } else if latest.values().any(|review| review["state"] == "APPROVED") {
            ReviewState::Approved
        } else {
            ReviewState::ReviewRequested
        }
    };
    Review {
        state,
        changes_requested: Some(changes_requested),
    }
}

/// The people whose latest review asked for changes on an older commit than
/// the head: the pull request has moved on and waits on them. The author and
/// bots are left out, since GitHub refuses to ask either.
pub(super) fn reviewers_to_ask_again(pull: &Value, reviews: &[Value]) -> Vec<String> {
    let head = pull["head"]["sha"].as_str().unwrap_or_default();
    let author = pull["user"]["login"].as_str().unwrap_or_default();
    let mut logins: Vec<String> = latest_reviews(reviews)
        .into_iter()
        .filter(|(login, review)| {
            review["state"] == "CHANGES_REQUESTED"
                && !head.is_empty()
                && review["commit_id"]
                    .as_str()
                    .is_some_and(|commit| commit != head)
                && !login.is_empty()
                && !login.eq_ignore_ascii_case(author)
                && review["user"]["type"].as_str() != Some("Bot")
        })
        .map(|(login, _)| login)
        .collect();
    logins.sort();
    logins
}

/// Each reviewer's latest review that said something; a plain comment or a
/// pending draft changes nothing.
fn latest_reviews(reviews: &[Value]) -> HashMap<String, &Value> {
    let mut latest = HashMap::new();
    for review in reviews {
        let state = review["state"].as_str().unwrap_or_default();
        if matches!(state, "COMMENTED" | "PENDING" | "") {
            continue;
        }
        let login = review["user"]["login"].as_str().unwrap_or_default();
        latest.insert(login.to_string(), review);
    }
    latest
}

/// One CI state out of check runs and the older commit statuses. A commit
/// nothing reported on is `NONE`, which the merge gate lets through.
pub fn ci_state(check_runs: &[Value], combined: &Value) -> CiState {
    let statuses = combined["statuses"]
        .as_array()
        .map(Vec::len)
        .unwrap_or_default();
    let combined_state = combined["state"].as_str().unwrap_or_default();
    if check_runs.is_empty() && statuses == 0 {
        return CiState::None;
    }
    let failed = check_runs.iter().any(|run| {
        run["conclusion"]
            .as_str()
            .is_some_and(is_failing_conclusion)
    }) || (statuses > 0 && matches!(combined_state, "failure" | "error"));
    if failed {
        return CiState::Failing;
    }
    let running = check_runs
        .iter()
        .any(|run| run["status"].as_str() != Some("completed"))
        || (statuses > 0 && combined_state == "pending");
    if running {
        CiState::Running
    } else {
        CiState::Passing
    }
}

/// Enough of a token to recognise it: its kind prefix and its last four.
pub fn token_hint(token: &str) -> String {
    const PREFIXES: &[&str] = &["github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_"];
    let prefix = PREFIXES
        .iter()
        .find(|p| token.starts_with(**p))
        .copied()
        .unwrap_or("");
    let chars: Vec<char> = token.chars().collect();
    let tail: String = if chars.len() >= prefix.len() + 8 {
        chars[chars.len() - 4..].iter().collect()
    } else {
        String::new()
    };
    format!("{prefix}…{tail}")
}

pub(super) fn is_merged(pull: &Value) -> bool {
    pull["merged"].as_bool() == Some(true) || !pull["merged_at"].is_null()
}

/// A GitHub timestamp in the form the rest of the database uses.
pub(super) fn timestamp(value: &Value) -> Option<String> {
    value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&Utc).to_rfc3339())
}

pub(super) fn parse_time(value: &Value) -> Option<DateTime<Utc>> {
    value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&Utc))
}

pub(super) fn non_empty(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
}
