//! How a run's report of its own end reaches the task: `/complete` reads a
//! `null` as a missing value, a report it still refuses is recorded on the
//! run, and the reaper then names the refusal instead of a silent runner.
//! A setup failure's note on the task quotes the setup's output.

use super::repo_less::{fixture, task};
use super::Engine;
use crate::api::{router, ApiState};
use crate::services::{IssueService, RunService};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use uuid::Uuid;

/// A setup failure as the runner words it: the reason on the first line,
/// the last lines of `setup.log` after it.
const SETUP_FAILED: &str = "The repository's setup command failed (exit 101): `just setup`. This is a problem of the repository's setup, not of the task.\n[stderr] error: failed to parse lock file at: /checkout/Cargo.lock\n[stderr] TOML parse error at line 2541, column 9";

/// A task with a running Developer run, behind the runner's API.
struct Served {
    base: String,
    engine: Arc<Engine>,
    issue: Uuid,
    run: Uuid,
    directory: PathBuf,
}

async fn served(tag: &str) -> Served {
    let (directory, engine, workspace, developer) = fixture(tag).await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap()
        .id;
    sqlx::query("update runs set status = 'running', last_heartbeat_at = ? where id = ?")
        .bind(Utc::now().to_rfc3339())
        .bind(run)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let engine = Arc::new(engine);
    let state = Arc::new(ApiState {
        engine: engine.clone(),
        token: "runner-token".into(),
        runner_id_default: "runner".into(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router(state)).await;
    });
    Served {
        base,
        engine,
        issue,
        run,
        directory,
    }
}

/// Posts `body` as the run's report; the answer's status and text.
async fn complete(served: &Served, body: Value) -> (u16, String) {
    let response = reqwest::Client::new()
        .post(format!(
            "{}/internal/runs/{}/complete",
            served.base, served.run
        ))
        .header("authorization", "Bearer runner-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap_or_default())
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

/// `runs.report_refused` for `run`.
async fn report_refused(engine: &Engine, run: Uuid) -> Option<String> {
    sqlx::query_scalar("select report_refused from runs where id = ?")
        .bind(run)
        .fetch_one(&engine.db.pool)
        .await
        .expect("runs has a report_refused column")
}

/// `runs.stop_kind` for `run`.
async fn stop_kind(engine: &Engine, run: Uuid) -> Option<String> {
    sqlx::query_scalar("select stop_kind from runs where id = ?")
        .bind(run)
        .fetch_one(&engine.db.pool)
        .await
        .expect("runs has a stop_kind column")
}

/// Puts the run's last heartbeat past the limit, so the reaper takes it.
async fn silence(engine: &Engine, run: Uuid) {
    sqlx::query("update runs set last_heartbeat_at = ? where id = ?")
        .bind(
            (Utc::now() - Duration::seconds(hulahoop_core::HEARTBEAT_DEAD_SECS + 60)).to_rfc3339(),
        )
        .bind(run)
        .execute(&engine.db.pool)
        .await
        .unwrap();
}

/// Done when 4, 3 and 6: the report HUL-150's runner sent, with
/// `changed_paths: null`, is taken. The run fails at once with the posted
/// error, the task is blocked, and its note states the setup failure and
/// quotes the setup's output, with what to do about it.
#[tokio::test]
async fn a_setup_failure_reported_with_null_changed_paths_is_taken_and_explained() {
    let served = served("report-null").await;
    let (status, text) = complete(
        &served,
        json!({ "status": "failed", "error": SETUP_FAILED, "changed_paths": null, "stop_kind": "setup" }),
    )
    .await;
    assert_eq!(status, 200, "{text}");

    let run = RunService::new(&served.engine.db)
        .get(served.run)
        .await
        .unwrap();
    assert_eq!(run.status, "failed");
    assert_eq!(run.error.as_deref(), Some(SETUP_FAILED));
    let issue = IssueService::new(&served.engine.db)
        .get(served.issue)
        .await
        .unwrap();
    assert_eq!(issue.status, "blocked");
    let note = pinned_note(&served.engine, served.issue).await;
    assert!(
        note.contains("> The repository's setup command failed (exit 101)"),
        "{note}"
    );
    assert!(
        note.contains("```"),
        "the output is in a code block: {note}"
    );
    assert!(
        note.contains("TOML parse error at line 2541, column 9"),
        "the note quotes the setup's output: {note}"
    );
    assert!(
        note.contains("Fix the repository's setup command in its settings"),
        "{note}"
    );
    let _ = fs::remove_dir_all(&served.directory);
}

/// Done when 4: a report without `changed_paths` is taken as before.
#[tokio::test]
async fn a_report_without_changed_paths_is_taken() {
    let served = served("report-missing").await;
    let (status, text) = complete(&served, json!({ "status": "failed", "error": "boom" })).await;
    assert_eq!(status, 200, "{text}");
    let run = RunService::new(&served.engine.db)
        .get(served.run)
        .await
        .unwrap();
    assert_eq!(run.status, "failed");
    assert_eq!(run.error.as_deref(), Some("boom"));
    let _ = fs::remove_dir_all(&served.directory);
}

/// Done when 4: `null` reads as missing in every defaulted field of the
/// report, not only `changed_paths`.
#[tokio::test]
async fn null_in_any_defaulted_field_of_a_report_is_taken() {
    for field in [
        "diff",
        "changed_paths",
        "body",
        "reminded",
        "tried_again",
        "session_expired",
        "artifact_limit_hit",
        "environment_files",
    ] {
        let served = served(&format!("report-null-{field}")).await;
        let mut body = json!({ "status": "failed", "error": "boom" });
        body[field] = Value::Null;
        let (status, text) = complete(&served, body).await;
        assert_eq!(status, 200, "null {field}: {text}");
        let run = RunService::new(&served.engine.db)
            .get(served.run)
            .await
            .unwrap();
        assert_eq!(run.status, "failed", "null {field}");
        assert_eq!(run.error.as_deref(), Some("boom"), "null {field}");
        let _ = fs::remove_dir_all(&served.directory);
    }
}

/// Done when 5, the server's side: a report it cannot read is still
/// refused with 422, and the refusal's text is kept on the run, which
/// stays running for the runner's bare report.
#[tokio::test]
async fn a_report_the_server_cannot_read_is_refused_and_recorded() {
    let served = served("report-refused").await;
    let (status, text) = complete(&served, json!({ "status": 5 })).await;
    assert_eq!(status, 422, "{text}");
    let kept = report_refused(&served.engine, served.run)
        .await
        .expect("the refusal is recorded");
    assert!(kept.contains("status"), "names the field: {kept}");
    let run = RunService::new(&served.engine.db)
        .get(served.run)
        .await
        .unwrap();
    assert_eq!(run.status, "running");
    let _ = fs::remove_dir_all(&served.directory);
}

/// Done when 5 and 6: a run whose report was refused and that then went
/// silent is declared dead naming the refusal, not a silent runner. It is
/// handed to a person at once, since starting it again would be refused
/// the same way, and it does not count toward the run cap.
#[tokio::test]
async fn the_reaper_names_a_refused_report_instead_of_a_silent_runner() {
    let served = served("reap-refused").await;
    let (status, _) = complete(&served, json!({ "status": 5 })).await;
    assert_eq!(status, 422);
    silence(&served.engine, served.run).await;

    assert_eq!(served.engine.reap_dead_runs().await.unwrap().len(), 1);
    let run = RunService::new(&served.engine.db)
        .get(served.run)
        .await
        .unwrap();
    let error = run.error.clone().unwrap_or_default();
    assert!(
        error.starts_with("the server refused the runner's report of how this run ended (")
            && error.ends_with("), so the run was declared dead"),
        "{error}"
    );
    assert!(!error.contains("heartbeating"), "{error}");
    assert_eq!(
        stop_kind(&served.engine, served.run).await.as_deref(),
        Some("report_refused"),
        "not tried again by the sweep: {error}"
    );
    assert_eq!(run.failure_category.as_deref(), Some("runner"));
    let issue = IssueService::new(&served.engine.db)
        .get(served.issue)
        .await
        .unwrap();
    assert_eq!(issue.status, "blocked", "handed to a person");
    let note = pinned_note(&served.engine, served.issue).await;
    assert!(
        note.contains("the server refused the runner's report"),
        "{note}"
    );
    let _ = fs::remove_dir_all(&served.directory);
}

/// A run that went silent with no refused report keeps today's reason.
#[tokio::test]
async fn a_silent_run_without_a_refused_report_keeps_the_heartbeat_reason() {
    let served = served("reap-silent").await;
    silence(&served.engine, served.run).await;

    assert_eq!(served.engine.reap_dead_runs().await.unwrap().len(), 1);
    let run = RunService::new(&served.engine.db)
        .get(served.run)
        .await
        .unwrap();
    assert_eq!(
        run.error.as_deref(),
        Some("the runner stopped heartbeating, so the run was declared dead")
    );
    assert_eq!(
        stop_kind(&served.engine, served.run).await.as_deref(),
        Some("host_lost")
    );
    let _ = fs::remove_dir_all(&served.directory);
}
