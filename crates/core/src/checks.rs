//! What counts as a failing check run, for the server's merge gate and the
//! runner's check watch alike, so both give one answer for one head.

/// Conclusions of a completed check run that make it a failure.
/// `success`, `neutral` and `skipped` pass.
pub const FAILING_CONCLUSIONS: [&str; 6] = [
    "failure",
    "cancelled",
    "timed_out",
    "action_required",
    "startup_failure",
    "stale",
];

/// Whether a check run's conclusion is one of [`FAILING_CONCLUSIONS`].
pub fn is_failing_conclusion(conclusion: &str) -> bool {
    FAILING_CONCLUSIONS.contains(&conclusion)
}
