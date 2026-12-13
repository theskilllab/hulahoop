//! The stop kind a finished run is stored with: what the runner reported,
//! corrected for the endings the server itself declares on a report.

use super::RunCompletion;
use hulahoop_core::{RunStatus, StopKind};

impl RunCompletion {
    /// The kind the runner reported. A name this build does not know (a
    /// newer runner's) reads as none, so it never refuses the report.
    pub(super) fn stop(&self) -> Option<StopKind> {
        let name = self.stop_kind.as_deref()?;
        let kind = StopKind::parse(name);
        if kind.is_none() {
            tracing::warn!(
                stop_kind = name,
                "a run reported a stop kind this server does not know"
            );
        }
        kind
    }
}

/// How a run that the server ends as `status` stopped, given the runner's
/// `reported` kind. `server_failed` is the server's own failure of a turn
/// that recorded nothing ("the agent changed no files…"), which no kind
/// names; `over_limit` fails a succeeded run whose artifacts are too large.
pub(super) fn final_stop(
    reported: Option<StopKind>,
    status: RunStatus,
    server_failed: bool,
    over_limit: bool,
) -> Option<StopKind> {
    if over_limit {
        return Some(StopKind::OutputLimit);
    }
    match status {
        RunStatus::Succeeded => None,
        _ if server_failed => None,
        RunStatus::TimedOut => reported.or(Some(StopKind::Timeout)),
        _ => reported,
    }
}
