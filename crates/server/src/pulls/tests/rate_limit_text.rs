//! The rate-limit reason, stored as a sync problem and given as the sync's
//! error, names when syncing resumes as a token the app words in the
//! device's clock.

use super::super::cache::rate_limit_reason;
use chrono::{DateTime, Utc};

#[test]
fn the_rate_limit_reason_carries_the_moment_as_a_token() {
    let until = DateTime::parse_from_rfc3339("2026-12-15T02:32:00Z")
        .unwrap()
        .with_timezone(&Utc);

    let reason = rate_limit_reason(until);

    assert_eq!(
        reason,
        "GitHub's rate limit was reached; syncing again after {at:2026-12-15T02:32:00Z}"
    );
    assert!(!reason.contains("UTC"), "{reason}");
}
