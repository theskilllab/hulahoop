//! The ran-again line names its moment as a token the app words in the
//! device's clock, never as a clock time in UTC.

use super::super::{ran_again_line, FailureReading, Source};
use chrono::{DateTime, Utc};

/// The token the app reads for `2026-12-15T02:32:00Z`.
const TOKEN: &str = "{at:2026-12-15T02:32:00Z}";

fn at() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-15T02:32:00Z")
        .unwrap()
        .with_timezone(&Utc)
}

fn reading(category: &str) -> FailureReading {
    FailureReading {
        category: category.to_string(),
        source: Source::Own,
    }
}

/// Whether `text` holds a clock time such as `2:32` or `14:32`.
fn holds_clock(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(4).any(|w| {
        w[0].is_ascii_digit() && w[1] == ':' && w[2].is_ascii_digit() && w[3].is_ascii_digit()
    })
}

/// The token is there exactly once, and nothing else names a time or a zone.
pub(super) fn assert_worded_by_the_app(text: &str, token: &str) {
    assert_eq!(text.matches(token).count(), 1, "{text}");
    assert!(!text.contains("UTC"), "{text}");
    let rest = text.replace(token, "");
    assert!(!holds_clock(&rest), "{text}");
}

#[test]
fn a_rate_limit_line_carries_the_moment_as_a_token() {
    let line = ran_again_line(&reading("rate_limit"), None, Some(at()));

    assert_worded_by_the_app(&line, TOKEN);
    assert!(
        line.contains(&format!(
            "the provider asked to slow down; it starts at {TOKEN}"
        )),
        "{line}"
    );
}

#[test]
fn a_passing_fault_line_carries_the_moment_as_a_token() {
    let line = ran_again_line(&reading("network"), None, Some(at()));

    assert_worded_by_the_app(&line, TOKEN);
    assert!(
        line.contains(&format!(
            "a passing fault outside the task; it starts at {TOKEN}"
        )),
        "{line}"
    );
}
