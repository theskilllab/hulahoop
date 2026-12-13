//! The merge gate's reading of a check run's conclusion. The runner's check
//! watch has the same test (`exec/github/checks/tests`); the two must agree.

use super::*;
use serde_json::json;

fn one_completed(conclusion: &str) -> CiState {
    ci_state(
        &[json!({"status": "completed", "conclusion": conclusion})],
        &Value::Null,
    )
}

#[test]
fn every_failing_conclusion_fails_the_gate() {
    for conclusion in [
        "failure",
        "timed_out",
        "cancelled",
        "action_required",
        "startup_failure",
        "stale",
    ] {
        assert_eq!(one_completed(conclusion), CiState::Failing, "{conclusion}");
    }
}

#[test]
fn a_passing_conclusion_passes_the_gate() {
    for conclusion in ["success", "neutral", "skipped"] {
        assert_eq!(one_completed(conclusion), CiState::Passing, "{conclusion}");
    }
}
