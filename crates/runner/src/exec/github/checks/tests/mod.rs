//! The check watch's reading of a check run's conclusion. The server's merge
//! gate has the same test (`pulls/tests/ci_state.rs`); the two must agree.

use super::*;
use serde_json::json;

fn failing_of(conclusion: Value) -> Vec<String> {
    failing_checks(&[json!({"name": "ci", "status": "completed", "conclusion": conclusion})])
}

#[test]
fn every_failing_conclusion_is_reported_failing() {
    for conclusion in [
        "failure",
        "timed_out",
        "cancelled",
        "action_required",
        "startup_failure",
        "stale",
    ] {
        assert_eq!(failing_of(json!(conclusion)), ["ci"], "{conclusion}");
    }
}

#[test]
fn a_passing_or_unfinished_check_is_not_failing() {
    for conclusion in [
        json!("success"),
        json!("neutral"),
        json!("skipped"),
        Value::Null,
    ] {
        assert!(failing_of(conclusion.clone()).is_empty(), "{conclusion}");
    }
}
