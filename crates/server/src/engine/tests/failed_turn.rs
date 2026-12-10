use super::repo_less::{fixture, task};
use super::{Engine, RunCompletion};
use crate::engine::failed_turn::{failure_note, Ended};
use crate::resume::host_lost;
use crate::services::{IssueService, RunService};
use chrono::{Duration, Utc};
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
            "error": "the agent exited with Some(1).\n{\"error\":\"authentication_failed\",\"error_status\":401}",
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
    assert!(note.contains("> the agent exited with Some(1)."), "{note}");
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
/// once more by itself, so the task stays where it is.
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
            "error": "the host ran out of memory, so the runner stopped this run",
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
    run.error = Some("the agent exited with Some(1).".to_string());
    run.credential_source = Some("Claude subscription".to_string());

    run.failure_category = Some("auth".to_string());
    let note = failure_note("Developer", &run, Ended::default(), None);
    assert!(
        note.contains("The Claude subscription login was refused. Check it in Connectors"),
        "{note}"
    );

    run.failure_category = Some("test_failure".to_string());
    let plain = failure_note("Developer", &run, Ended::default(), None);
    assert!(!plain.contains("Connectors"), "{plain}");
    assert!(plain.starts_with("Developer's run failed:"), "{plain}");

    let _ = fs::remove_dir_all(directory);
}

/// What the runner reports when it stopped the only run on a host out of
/// memory. Restarting it would meet the same wall, so it opens differently
/// from the stop that is queued again.
const LONE_MEMORY_STOP: &str = "this run was stopped because the host ran out of memory and it was the only run, so it is not started again by itself. The host had 498 MB available of 15934 MB (stalled 31% of the time); the run held 8120 MB, 5210 MB of it in rustc. Free memory on the host or give the build fewer jobs, then resume.";

/// A lone run the memory guard stopped is run again once by itself, with the
/// larger memory need recorded; stopped the same way again, the task is
/// blocked with the runner's line pinned for a person, the run counts as
/// the runner's failure, and the sweep leaves it alone.
#[tokio::test]
async fn a_lone_run_stopped_for_memory_goes_to_a_person() {
    let (directory, engine, workspace, developer) = fixture("failed-lone-memory").await;
    let issue = task(&engine, workspace, 1).await;
    let first = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let stopped = serde_json::json!({ "status": "failed", "error": LONE_MEMORY_STOP });
    fail(&engine, first.id, stopped.clone()).await;
    let run = RunService::new(&engine.db)
        .live_on(issue)
        .await
        .unwrap()
        .expect("run again once by itself");
    assert!(run.memory_floor_bytes.is_some());
    fail(&engine, run.id, stopped).await;

    let task_now = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(task_now.status, "blocked");
    let (note, author, tied) = pinned(&engine, issue).await.expect("the reason is pinned");
    assert_eq!(author, "server");
    assert_eq!(tied, Some(run.id));
    assert!(note.contains(LONE_MEMORY_STOP), "{note}");
    let finished = RunService::new(&engine.db).get(run.id).await.unwrap();
    assert_eq!(finished.failure_category.as_deref(), Some("runner"));

    // Long enough ago for the sweep to look at it.
    let then = Utc::now() - Duration::minutes(5);
    sqlx::query("update issues set updated_at = ? where id = ?")
        .bind(then)
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    sqlx::query("update runs set finished_at = ? where id = ?")
        .bind(then)
        .bind(run.id)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    assert!(!engine.resume_owed_turns().await.unwrap().contains(&issue));
    assert!(RunService::new(&engine.db)
        .live_on(issue)
        .await
        .unwrap()
        .is_none());

    let _ = fs::remove_dir_all(directory);
}

/// The opening words are the contract between runner and server: the stop
/// that is queued again is the host's loss, the lone one is not.
#[test]
fn only_the_stop_that_is_queued_again_reads_as_the_hosts_loss() {
    assert!(host_lost(
        "the host ran out of memory, so this run was stopped: it was the lowest-ranked one running. It is queued again and starts by itself when there is room. The host had 498 MB available (stalled 31% of the time)."
    ));
    assert!(!host_lost(LONE_MEMORY_STOP));
}
