use super::repo_less::{fixture, task};
use super::{Engine, RunCompletion};
use crate::engine::failed_turn::{failure_note, Ended};
use crate::services::{IssueService, RunService};
use std::fs;
use uuid::Uuid;

async fn fail(engine: &Engine, run: Uuid, completion: serde_json::Value) {
    let completion: RunCompletion = serde_json::from_value(completion).unwrap();
    engine.complete_run(run, completion).await.unwrap();
}

async fn pinned(engine: &Engine, issue: Uuid) -> Option<(String, String, Option<Uuid>)> {
    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    let id = issue.pinned_comment_id?;
    sqlx::query_as("select body, author_type, run_id from comments where id = ?")
        .bind(id)
        .fetch_optional(&engine.db.pool)
        .await
        .unwrap()
}

/// A failed run blocks its task with the server's reason pinned and tied to
/// the run, which is what puts it in the Inbox. The note quotes the first
/// line of the error only and says the runner already tried once more.
#[tokio::test]
async fn a_failed_run_goes_to_a_person_with_its_reason() {
    let (directory, engine, workspace, developer) = fixture("failed-inbox").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    fail(
        &engine,
        run.id,
        serde_json::json!({
            "status": "failed",
            "error": "the agent exited with status 1.\n{\"error\":\"authentication_failed\",\"error_status\":401}",
            "tried_again": true,
        }),
    )
    .await;

    let (note, author, tied) = pinned(&engine, issue).await.expect("the reason is pinned");
    assert_eq!(author, "server");
    assert_eq!(tied, Some(run.id));
    assert!(
        note.starts_with("Developer's run failed, and failed again"),
        "{note}"
    );
    assert!(note.contains("> the agent exited with status 1."), "{note}");
    assert!(!note.contains("authentication_failed"), "{note}");
    assert!(note.contains("Resume runs Developer again"), "{note}");
    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(issue.status, "blocked");

    let _ = fs::remove_dir_all(directory);
}

/// Resuming a task its failed run blocked starts the same agent on the same
/// turn, takes the note off the pin and puts the task back where it was.
#[tokio::test]
async fn resuming_a_failed_run_starts_its_agent_again() {
    let (directory, engine, workspace, developer) = fixture("failed-resume").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    fail(
        &engine,
        run.id,
        serde_json::json!({ "status": "failed", "error": "boom" }),
    )
    .await;

    let resumed = engine.resume_issue(issue, "").await.unwrap();

    assert_eq!(resumed.status, "in_progress");
    assert!(resumed.pinned_comment_id.is_none());
    let again = RunService::new(&engine.db)
        .live_on(issue)
        .await
        .unwrap()
        .expect("the agent was started again");
    assert_ne!(again.id, run.id);
    assert_eq!(again.agent_id, developer);
    assert_eq!(again.parent_run_id, run.parent_run_id);

    let _ = fs::remove_dir_all(directory);
}

/// A run the host cut short is not handed to a person: the sweep tries it
/// once more by itself, so the task stays where it is. Its kind says so,
/// not its words.
#[tokio::test]
async fn a_run_the_host_cut_short_is_left_for_the_sweep() {
    let (directory, engine, workspace, developer) = fixture("failed-lost").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    fail(
        &engine,
        run.id,
        serde_json::json!({
            "status": "failed",
            "error": "Reworded: the runner made room on the host by stopping this run.",
            "stop_kind": "memory_queued",
        }),
    )
    .await;

    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(issue.status, "in_progress");
    assert!(issue.pinned_comment_id.is_none());

    let _ = fs::remove_dir_all(directory);
}

/// The note says what to do about a failure a person has to fix: which login
/// to check, by the name the run's credential goes by.
#[tokio::test]
async fn the_note_says_what_to_do_about_a_refused_login() {
    let (directory, engine, workspace, developer) = fixture("failed-advice").await;
    let issue = task(&engine, workspace, 1).await;
    let mut run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    run.error = Some("the agent exited with status 1.".to_string());
    run.credential_source = Some("Claude subscription".to_string());

    run.failure_category = Some("auth".to_string());
    let note = failure_note("Developer", &run, Ended::default(), None, None);
    assert!(
        note.contains("The Claude subscription login was refused. Check it in Connectors"),
        "{note}"
    );

    run.failure_category = Some("test_failure".to_string());
    let plain = failure_note("Developer", &run, Ended::default(), None, None);
    assert!(!plain.contains("Connectors"), "{plain}");
    assert!(plain.starts_with("Developer's run failed:"), "{plain}");

    let _ = fs::remove_dir_all(directory);
}
