//! Pull requests: the person's GitHub token, the cached list, review and merge.
//!
//! The list is a cache. The desktop polls every few seconds, and asking GitHub
//! that often would spend the rate limit on nothing, so the server syncs every
//! linked repository in the background and the list reads SQLite. One pull
//! request opened for review is fetched live, because a person deciding whether
//! to merge should see what GitHub sees now.
//!
//! Reviews and merges are made as the person, with their own token, and always
//! on GitHub first: only when GitHub has accepted a review or a merge does the
//! linked task move. A refusal leaves the task exactly where it was and hands
//! GitHub's reason to the person.
//!
//! The working diff of a live run is here too, because it is what "Watch live"
//! on a pull request shows: the runner reports it while the agent works, and a
//! subscription streams it to whoever is watching.

use std::time::Duration;

pub use cache::{GithubCache, SyncSignal};
pub use gate::{gate, Gate};
pub use reading::{ci_state, review, review_state, token_hint, Review};
pub(crate) use rows::LinkedRepo;
pub use types::{
    CheckRun, CiState, DiffSide, GithubAccount, MergeMethod, MergeableState, PullRequest,
    PullRequestComment, PullRequestDetail, PullRequestFile, PullRequestFilter, PullRequestReview,
    ReviewEvent, ReviewState, RunDiff,
};

/// How often the background sync runs.
pub const SYNC_INTERVAL: Duration = Duration::from_secs(120);
/// Closed and merged pull requests stay in the list this long after they close.
const KEEP_CLOSED_DAYS: i64 = 30;
/// CI that has settled is asked again after this long; CI still running is
/// asked on every sync.
const CI_RECHECK_MINUTES: i64 = 10;
/// The `provider` of a person's GitHub token in `personal_tokens`.
const PROVIDER: &str = "github";
/// How many repositories a new token is probed in at once.
const TOKEN_PROBES_AT_ONCE: usize = 4;
/// The `meta` key holding when the last sync finished.
const SYNCED_AT_KEY: &str = "pull_requests_synced_at";

/// Why every review and merge button is off when there is no token.
pub const NO_TOKEN_REASON: &str = "Add your GitHub token in Settings → Personal";
/// GitHub refuses a review from the pull request's own author.
pub const OWN_PULL_REASON: &str = "GitHub does not let you review your own pull request";

mod account;
mod branch;
mod branch_choice;
mod cache;
mod conflict_check;
mod description;
mod detail;
mod feedback;
mod gate;
mod given_text;
mod list;
mod live_diff;
mod merge;
mod merge_state;
mod reading;
mod rerun_wait;
mod review;
mod rows;
mod sync;
#[cfg(test)]
pub(crate) mod tests;
mod types;
pub(crate) mod upkeep;
