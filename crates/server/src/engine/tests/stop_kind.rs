//! A run's ending is decided by its `stop_kind`, never by the words of its
//! error: the sentences are for people and can be reworded freely. Each
//! test words its error so that no sentence matcher could read it.

use super::repo_less::{fixture, task};
use super::{Engine, RunCompletion};
use crate::services::{IssueService, RunService};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

/// Wording no matcher knows, for a kind that has to decide alone.
const ANY_WORDS: &str = "Reworded on purpose: nothing here is an opening the server knows.";

async fn complete(engine: &Engine, run: Uuid, completion: Value) {
    let completion: RunCompletion = serde_json::from_value(completion).unwrap();
    engine.complete_run(run, completion).await.unwrap();
}

/// A task in progress with a Developer run started on it.
async fn started(tag: &str) -> (PathBuf, Engine, Uuid, Uuid) {
    let (directory, engine, workspace, developer) = fixture(tag).await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap()
        .id;
    (directory, engine, issue, run)
}

/// `runs.stop_kind` of `run`.
async fn stored_kind(engine: &Engine, run: Uuid) -> Option<String> {
    sqlx::query_scalar("select stop_kind from runs where id = ?")
        .bind(run)
        .fetch_one(&engine.db.pool)
        .await
        .expect("runs has a stop_kind column")
}

async fn category(engine: &Engine, run: Uuid) -> Option<String> {
    RunService::new(&engine.db)
        .get(run)
        .await
        .unwrap()
        .failure_category
}

async fn status(engine: &Engine, issue: Uuid) -> String {
    IssueService::new(&engine.db)
        .get(issue)
        .await
        .unwrap()
        .status
}

async fn pinned_note(engine: &Engine, issue: Uuid) -> String {
    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    let id = issue.pinned_comment_id.expect("a note is pinned");
    sqlx::query_scalar("select body from comments where id = ?")
        .bind(id)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap()
}

/// Puts the task and its runs far enough back for the sweep to look.
async fn settle(engine: &Engine, issue: Uuid) {
    let then = Utc::now() - Duration::minutes(5);
    sqlx::query("update issues set updated_at = ? where id = ?")
        .bind(then)
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    sqlx::query("update runs set finished_at = ? where issue_id = ? and finished_at is not null")
        .bind(then)
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
}

/// Done when 2: the queued memory stop is the host's loss by its kind
/// alone. It is filed `runner`, stored with its kind, and the task stays
/// where it is for the sweep.
#[tokio::test]
async fn a_queued_memory_stop_is_known_by_its_kind_not_its_words() {
    let (directory, engine, issue, run) = started("kind-queued").await;
    complete(
        &engine,
        run,
        json!({ "status": "failed", "error": ANY_WORDS, "stop_kind": "memory_queued" }),
    )
    .await;

    assert_eq!(
        stored_kind(&engine, run).await.as_deref(),
        Some("memory_queued")
    );
    assert_eq!(category(&engine, run).await.as_deref(), Some("runner"));
    assert_eq!(status(&engine, issue).await, "in_progress");
    let _ = fs::remove_dir_all(directory);
}

/// Decision 4: no sentence fallback. The old queued-stop wording without a
/// kind is an ordinary failure: it goes to a person and counts.
#[tokio::test]
async fn the_old_memory_sentence_without_a_kind_is_an_ordinary_failure() {
    let (directory, engine, issue, run) = started("kind-none").await;
    complete(
        &engine,
        run,
        json!({
            "status": "failed",
            "error": "the host ran out of memory, so this run was stopped: it was the newest one running.",
        }),
    )
    .await;

    assert_eq!(stored_kind(&engine, run).await, None);
    assert_ne!(category(&engine, run).await.as_deref(), Some("runner"));
    assert_eq!(status(&engine, issue).await, "blocked");
    let _ = fs::remove_dir_all(directory);
}

/// Done when 3: a lone memory stop is filed `out_of_memory` and counts
/// toward the run cap. It is still run again once with a memory floor;
/// stopped the same way again, the task goes to a person with the
/// runner's line pinned, and the sweep leaves it alone.
#[tokio::test]
async fn a_lone_memory_stop_counts_toward_the_cap_and_goes_to_a_person() {
    let (directory, engine, issue, first) = started("kind-lone").await;
    let stopped = json!({ "status": "failed", "error": ANY_WORDS, "stop_kind": "memory_lone" });
    complete(&engine, first, stopped.clone()).await;
    let again = RunService::new(&engine.db)
        .live_on(issue)
        .await
        .unwrap()
        .expect("run again once by itself");
    assert!(again.memory_floor_bytes.is_some());
    complete(&engine, again.id, stopped).await;

    assert_eq!(status(&engine, issue).await, "blocked");
    assert!(pinned_note(&engine, issue).await.contains(ANY_WORDS));
    assert_eq!(
        stored_kind(&engine, again.id).await.as_deref(),
        Some("memory_lone")
    );
    assert_eq!(
        category(&engine, first).await.as_deref(),
        Some("out_of_memory")
    );
    assert_eq!(
        category(&engine, again.id).await.as_deref(),
        Some("out_of_memory")
    );
    // The first is an attempt; the second is Hulahoop's own remedy.
    let attempts = RunService::new(&engine.db)
        .attempts_since(issue, "1970-01-01T00:00:00Z")
        .await
        .unwrap();
    assert_eq!(attempts, 1, "the lone stop counts toward the run cap");

    settle(&engine, issue).await;
    assert!(!engine.resume_owed_turns().await.unwrap().contains(&issue));
    assert!(RunService::new(&engine.db)
        .live_on(issue)
        .await
        .unwrap()
        .is_none());
    let _ = fs::remove_dir_all(directory);
}

/// Done when 4: the runner's own refused-report ending is filed `runner`
/// and goes to a person, since starting it again would be refused alike.
#[tokio::test]
async fn the_runner_s_refused_report_is_filed_runner_and_goes_to_a_person() {
    let (directory, engine, issue, run) = started("kind-refused").await;
    complete(
        &engine,
        run,
        json!({
            "status": "failed",
            "error": "the server refused this run's report, so its work was not recorded: changed_paths: invalid type",
            "stop_kind": "report_refused",
        }),
    )
    .await;

    assert_eq!(
        stored_kind(&engine, run).await.as_deref(),
        Some("report_refused")
    );
    assert_eq!(category(&engine, run).await.as_deref(), Some("runner"));
    assert_eq!(status(&engine, issue).await, "blocked");
    let _ = fs::remove_dir_all(directory);
}

/// Decision 5: a harness killed by a signal is filed `killed`.
#[tokio::test]
async fn a_signal_is_filed_killed() {
    let (directory, engine, issue, run) = started("kind-signal").await;
    complete(
        &engine,
        run,
        json!({ "status": "failed", "error": ANY_WORDS, "stop_kind": "signal" }),
    )
    .await;

    assert_eq!(stored_kind(&engine, run).await.as_deref(), Some("signal"));
    assert_eq!(category(&engine, run).await.as_deref(), Some("killed"));
    assert_eq!(status(&engine, issue).await, "blocked");
    let _ = fs::remove_dir_all(directory);
}

/// Decision 1: a kind from a newer runner never refuses the report; it is
/// read as none, so the failure is an ordinary one.
#[tokio::test]
async fn an_unknown_stop_kind_is_taken_and_read_as_none() {
    let (directory, engine, issue, run) = started("kind-unknown").await;
    let completion: RunCompletion = serde_json::from_value(json!({
        "status": "failed",
        "error": ANY_WORDS,
        "stop_kind": "a_kind_from_a_newer_runner",
    }))
    .unwrap();
    engine
        .complete_run(run, completion)
        .await
        .expect("an unknown kind does not refuse the report");

    assert_eq!(stored_kind(&engine, run).await, None);
    assert_eq!(category(&engine, run).await.as_deref(), Some("other"));
    assert_eq!(status(&engine, issue).await, "blocked");
    let _ = fs::remove_dir_all(directory);
}

/// The setup output is quoted because the kind says setup, whatever the
/// first line of the error says.
#[tokio::test]
async fn a_setup_failure_is_quoted_by_its_kind_whatever_its_first_line() {
    let (directory, engine, issue, run) = started("kind-setup").await;
    complete(
        &engine,
        run,
        json!({
            "status": "failed",
            "error": format!("{ANY_WORDS}\n[stderr] error: failed to parse lock file\n[stderr] TOML parse error at line 2541, column 9"),
            "stop_kind": "setup",
        }),
    )
    .await;

    assert_eq!(category(&engine, run).await.as_deref(), Some("setup"));
    let note = pinned_note(&engine, issue).await;
    assert!(
        note.contains("```"),
        "the output is in a code block: {note}"
    );
    assert!(
        note.contains("TOML parse error at line 2541, column 9"),
        "the note quotes the setup's output: {note}"
    );
    let _ = fs::remove_dir_all(directory);
}

/// A run that timed out with no kind is stored as `timeout`.
#[tokio::test]
async fn a_timed_out_run_without_a_kind_is_stored_as_timeout() {
    let (directory, engine, _issue, run) = started("kind-timeout").await;
    complete(
        &engine,
        run,
        json!({ "status": "timed_out", "error": ANY_WORDS }),
    )
    .await;

    assert_eq!(stored_kind(&engine, run).await.as_deref(), Some("timeout"));
    assert_eq!(category(&engine, run).await.as_deref(), Some("timeout"));
    let _ = fs::remove_dir_all(directory);
}

/// A succeeded report over the artifact limit fails as `output_limit`.
#[tokio::test]
async fn a_success_over_the_artifact_limit_is_stored_as_output_limit() {
    let (directory, engine, _issue, run) = started("kind-artifacts").await;
    complete(
        &engine,
        run,
        json!({ "status": "succeeded", "body": "Done.", "artifact_limit_hit": true }),
    )
    .await;

    let finished = RunService::new(&engine.db).get(run).await.unwrap();
    assert_eq!(finished.status, "failed");
    assert_eq!(
        stored_kind(&engine, run).await.as_deref(),
        Some("output_limit")
    );
    assert_eq!(finished.failure_category.as_deref(), Some("artifact_limit"));
    let _ = fs::remove_dir_all(directory);
}

/// The server's own error writes `server_error`, and stays out of the cap.
#[tokio::test]
async fn a_server_error_is_stored_as_server_error() {
    let (directory, engine, workspace, developer) = fixture("kind-server").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap()
        .id;
    engine
        .finish_server_error(issue, developer, "a column was null", run)
        .await
        .unwrap();

    assert_eq!(
        stored_kind(&engine, run).await.as_deref(),
        Some("server_error")
    );
    assert_eq!(category(&engine, run).await.as_deref(), Some("runner"));
    let _ = fs::remove_dir_all(directory);
}
