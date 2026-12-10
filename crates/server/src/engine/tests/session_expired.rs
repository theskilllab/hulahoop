//! A run whose harness still ended on an expired session after the runner's
//! own try on the current sign-in: the server knows why without a decision
//! model and tells a person to sign in again.

use super::repo_less::{fixture, task};
use super::RunCompletion;
use crate::services::{IssueService, RunService};
use serde_json::json;
use std::fs;

const EXPIRED: &str = "the agent exited with Some(1).\nFailed to authenticate: OAuth session expired and could not be refreshed";

/// The completion's flag makes the run an `auth` failure with no decision
/// model connected. Hulahoop runs the turn once more by itself; ending the
/// same way again blocks the task with the sign-in reason.
#[tokio::test]
async fn an_expired_session_runs_once_more_then_blocks_with_the_sign_in_reason() {
    let (directory, engine, workspace, developer) = fixture("session-expired").await;
    let issue = task(&engine, workspace, 1).await;
    let first = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let expired = json!({
        "status": "failed",
        "error": EXPIRED,
        "tried_again": true,
        "session_expired": true,
    });
    let completion: RunCompletion = serde_json::from_value(expired.clone()).unwrap();
    engine.complete_run(first.id, completion).await.unwrap();
    let run = RunService::new(&engine.db)
        .live_on(issue)
        .await
        .unwrap()
        .expect("run once more by itself");
    sqlx::query("update runs set credential_source = 'Claude subscription' where id = ?")
        .bind(run.id)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let completion: RunCompletion = serde_json::from_value(expired).unwrap();
    engine.complete_run(run.id, completion).await.unwrap();

    let ended = RunService::new(&engine.db).get(run.id).await.unwrap();
    assert_eq!(ended.failure_category.as_deref(), Some("auth"));
    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(issue.status, "blocked");
    let pinned = issue.pinned_comment_id.expect("the reason is pinned");
    let (note,): (String,) = sqlx::query_as("select body from comments where id = ?")
        .bind(pinned)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(
        note.contains(
            "The Claude subscription sign-in expired and could not be renewed. \
             Sign in again in Connectors, then resume."
        ),
        "{note}"
    );
    assert!(!note.contains("was refused"), "{note}");
    let (runs,): (i64,) = sqlx::query_as("select count(*) from runs where issue_id = ?")
        .bind(issue.id)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(runs, 2, "the runner's own tries are not runs of their own");

    let _ = fs::remove_dir_all(directory);
}

/// The same error without the runner's flag is read as before: the server
/// does not guess an expired session from text it was not told about.
#[tokio::test]
async fn without_the_flag_no_sign_in_advice_is_given() {
    let (directory, engine, workspace, developer) = fixture("session-unflagged").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let completion: RunCompletion =
        serde_json::from_value(json!({"status": "failed", "error": "it broke"})).unwrap();
    engine.complete_run(run.id, completion).await.unwrap();
    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    let pinned = issue.pinned_comment_id.expect("the reason is pinned");
    let (note,): (String,) = sqlx::query_as("select body from comments where id = ?")
        .bind(pinned)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(!note.contains("Sign in again"), "{note}");
    let _ = fs::remove_dir_all(directory);
}
