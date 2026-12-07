//! How big a run's published head is.

use super::RunCompletion;
use crate::services::runs::DiffSize;
use hulahoop_core::diff::DiffSummary;

/// The size to record for a run's head. The runner counts the uncut diff, so
/// its counts win; the diff the server received is cut at a limit and empty
/// in a minimal completion, so it is only a fallback for an older runner, and
/// an empty one says nothing rather than `+0 −0`.
pub fn diff_size(payload: &RunCompletion, counted: &DiffSummary) -> Option<DiffSize> {
    if let (Some(additions), Some(deletions)) = (payload.additions, payload.deletions) {
        return Some(DiffSize {
            additions,
            deletions,
        });
    }
    if payload.diff.is_empty() {
        return None;
    }
    Some(DiffSize {
        additions: counted.added,
        deletions: counted.removed,
    })
}
