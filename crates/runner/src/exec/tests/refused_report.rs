//! A run's report never goes out with a field the server cannot read, and
//! one the server refuses anyway is logged and sent again in a bare form
//! the server takes, so the run ends with its real reason and not by the
//! heartbeat check.

use super::concurrent_runs::{fake_server_with_status, posted_to, temp_root, Seen};
use super::*;
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::{Arc, Mutex as StdMutex};
use tracing::{subscriber, Level};

/// What the server said about the first report in HUL-150.
const REFUSAL: &str = "Failed to deserialize the JSON body into the target type: changed_paths: invalid type: null, expected a sequence";

/// A setup failure's reason, first line and the setup's output after it.
const SETUP_FAILED: &str = "The repository's setup command failed (exit 101): `just setup`. This is a problem of the repository's setup, not of the task.\nerror: failed to parse lock file\nTOML parse error at line 2541, column 9";

/// A fake server that refuses the first `refused` posts to `/complete`
/// with 422 and `REFUSAL`, and takes every later one.
async fn refusing(refused: usize) -> (Executor, Seen) {
    let count = Arc::new(StdMutex::new(0usize));
    let (base, seen) = fake_server_with_status(move |path, _| {
        if !path.ends_with("/complete") {
            return (200, json!({}));
        }
        let mut count = count.lock().unwrap();
        *count += 1;
        if *count <= refused {
            (422, json!(REFUSAL))
        } else {
            (200, json!({}))
        }
    })
    .await;
    let root = temp_root("refused-report");
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    (Executor::new(client, root), seen)
}

/// Every place in `value` that holds `null`, as a path.
fn nulls(value: &Value, at: &str, found: &mut Vec<String>) {
    match value {
        Value::Null => found.push(at.to_string()),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                nulls(item, &format!("{at}[{index}]"), found);
            }
        }
        Value::Object(fields) => {
            for (key, item) in fields {
                nulls(item, &format!("{at}.{key}"), found);
            }
        }
        _ => {}
    }
}

#[derive(Clone, Default)]
struct Captured(Arc<StdMutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Done when 4, the runner's side: trimming a report that names no
/// changed paths adds no `changed_paths` key, and so no `null`, which the
/// server refused; nor does the minimal form.
#[test]
fn trimming_a_report_adds_no_key_it_did_not_have() {
    let report = json!({ "status": "failed", "error": "boom" });
    let trimmed = trim_completion(report);
    assert!(
        trimmed.get("changed_paths").is_none(),
        "the trim added a key: {trimmed}"
    );
    let minimal = minimal_completion(&trimmed);
    let mut found = Vec::new();
    nulls(&minimal, "", &mut found);
    found.retain(|path| path != ".plan");
    assert!(
        found.is_empty(),
        "the minimal report holds null at {found:?}"
    );
}

/// Done when 5: a failure report the server refuses is logged as an error
/// naming the run and the field, then posted once more, bare: no `null`
/// anywhere, the real reason first, and a last line saying the full report
/// was refused, with the server's text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_failure_report_is_logged_and_posted_again_bare() {
    let captured = Captured::default();
    let writer = captured.clone();
    // nextest runs each test in its own process, so the global subscriber
    // is this test's alone.
    let _ = subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let (executor, seen) = refusing(1).await;
    let report = json!({
        "status": "failed",
        "error": SETUP_FAILED,
        "stop_kind": "setup",
        "exit_code": 101,
        "plan": null,
        "peakMemoryBytes": 10,
    });
    executor
        .post_completion("run-refused", report)
        .await
        .expect("the bare report was taken");

    let posts = posted_to(&seen, "/internal/runs/run-refused/complete");
    assert_eq!(posts.len(), 2, "refused once, then posted bare: {posts:#?}");
    let bare = &posts[1];
    let mut found = Vec::new();
    nulls(bare, "", &mut found);
    assert!(
        found.is_empty(),
        "the bare report holds null at {found:?}: {bare}"
    );
    assert_eq!(bare["status"], "failed", "{bare}");
    assert_eq!(bare["exit_code"], 101, "{bare}");
    assert_eq!(
        bare["stop_kind"], "setup",
        "keeps the failure's kind: {bare}"
    );
    assert_eq!(bare["diff"], "", "{bare}");
    assert_eq!(bare["changed_paths"], json!([]), "{bare}");
    let error = bare["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with(SETUP_FAILED),
        "the real reason is first: {error}"
    );
    let last = error.lines().last().unwrap_or_default();
    assert!(
        last.starts_with("The server refused the full report of this run: ")
            && last.contains("changed_paths: invalid type"),
        "the last line names the refusal: {error}"
    );

    let log = String::from_utf8_lossy(&captured.0.lock().unwrap()).to_string();
    assert!(
        log.lines().any(|line| line.contains("ERROR")
            && line.contains("run-refused")
            && line.contains("changed_paths")),
        "an error line names the run and the field:\n{log}"
    );
}

/// Done when 5: a `succeeded` report the server refuses cannot be recorded
/// as a success; the bare report says the run failed because of it.
#[tokio::test]
async fn a_refused_succeeded_report_arrives_as_failed_naming_the_refusal() {
    let (executor, seen) = refusing(1).await;
    let report = json!({
        "status": "succeeded",
        "body": "All done.",
        "diff": "diff --git a/x b/x\n+x\n",
        "changed_paths": ["x"],
        "commit": "abc123",
    });
    executor
        .post_completion("run-ok-refused", report)
        .await
        .expect("the bare report was taken");

    let posts = posted_to(&seen, "/internal/runs/run-ok-refused/complete");
    assert_eq!(posts.len(), 2, "{posts:#?}");
    let bare = &posts[1];
    assert_eq!(bare["status"], "failed", "{bare}");
    assert_eq!(bare["stop_kind"], "report_refused", "{bare}");
    let error = bare["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("the server refused this run's report, so its work was not recorded: ")
            && error.contains("changed_paths: invalid type"),
        "{error}"
    );
    assert_eq!(bare["changed_paths"], json!([]), "{bare}");
}

/// A bare report refused too is an error naming both refusals, after two
/// posts and no more.
#[tokio::test]
async fn a_refused_bare_report_is_an_error() {
    let (executor, seen) = refusing(2).await;
    let result = executor
        .post_completion("run-twice", json!({ "status": "failed", "error": "boom" }))
        .await;
    let error = result.expect_err("both reports were refused").to_string();
    assert_eq!(
        posted_to(&seen, "/internal/runs/run-twice/complete").len(),
        2,
        "refused, then posted bare once"
    );
    assert!(error.contains("changed_paths: invalid type"), "{error}");
}
