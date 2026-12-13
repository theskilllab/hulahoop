//! Every ending the runner reports carries its `stop_kind`, the field the
//! server decides from; the error beside it is a sentence for people.

use super::concurrent_runs::{
    harness_turn_with, nothing_recorded, tool_turn, tools_up, verdict_recorded,
};
use serde_json::{json, Value};

/// The error of `body`, which must never print an `Option`.
fn error_of(body: &Value) -> String {
    let error = body["error"].as_str().unwrap_or_default().to_string();
    assert!(!error.contains("None"), "an Option leaked: {error}");
    assert!(!error.contains("Some("), "an Option leaked: {error}");
    error
}

/// A harness that exits non-zero by itself quit: kind `quit`, and the
/// sentence names the status as a number.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_exits_with_a_status_reports_quit() {
    let turn = tool_turn(
        "kind-quit",
        "echo 'it broke' >&2\nexit 1",
        tools_up(),
        nothing_recorded(),
    )
    .await;
    let body = &turn.completion;
    assert_eq!(body["status"], "failed", "{body}");
    assert_eq!(body["stop_kind"], "quit", "{body}");
    let error = error_of(body);
    assert!(
        error.starts_with("the agent exited with status 1."),
        "{error}"
    );
}

/// A harness killed by a signal reports `signal`, and the sentence names
/// the signal, not `None`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_killed_by_a_signal_reports_signal() {
    let turn = tool_turn("kind-signal", "kill -9 $$", tools_up(), nothing_recorded()).await;
    let body = &turn.completion;
    assert_eq!(body["status"], "failed", "{body}");
    assert_eq!(body["stop_kind"], "signal", "{body}");
    let error = error_of(body);
    assert!(
        error.starts_with("the agent was killed by signal 9."),
        "{error}"
    );
}

/// A run past its wall clock reports `timeout`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_past_its_wall_clock_reports_timeout() {
    let turn = harness_turn_with(
        "kind-timeout",
        "fake",
        "sleep 30",
        tools_up(),
        verdict_recorded(),
        |_, handed, _| handed["spec"]["timeout_minutes"] = json!(0),
    )
    .await;
    let body = &turn.completion;
    assert_eq!(body["status"], "timed_out", "{body}");
    assert_eq!(body["stop_kind"], "timeout", "{body}");
}

/// A run that ended cleanly carries no kind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_that_succeeded_carries_no_kind() {
    let turn = tool_turn("kind-none", "exit 0", tools_up(), verdict_recorded()).await;
    let body = &turn.completion;
    assert_eq!(body["status"], "succeeded", "{body}");
    assert!(body["stop_kind"].is_null(), "{body}");
}
