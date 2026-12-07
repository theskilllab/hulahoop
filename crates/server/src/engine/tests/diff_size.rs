//! A run's diff size: counted when it publishes a head, and only then.

use super::Engine;
use super::RunCompletion;
use crate::db::Db;
use crate::engine::diff_size::diff_size;
use crate::model::Run;
use crate::services::runs::DiffSize;
use crate::services::RunService;
use chrono::{Duration, Utc};
use hulahoop_core::diff::summarize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// Three lines added and one removed in a file that counts.
const PATCH: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,4 @@\n keep\n-old\n+new\n+more\n+most\n";

fn completion(value: Value) -> RunCompletion {
    serde_json::from_value(value).unwrap()
}

/// A task in progress with a Developer and a Reviewer, the Developer's work
/// published and reviewed once, and one more run of `turn` running.
async fn one_more_turn(tag: &str, turn: &str) -> (PathBuf, Engine, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let (head, review_run, running) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Size',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'SIZ-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',2,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();
    let turn_agent = if turn == "Reviewer" {
        reviewer
    } else {
        developer
    };
    for (id, agent, status, bookmark) in [
        (head, developer, "succeeded", Some("issue/x/head/1")),
        (review_run, reviewer, "succeeded", None),
        (running, turn_agent, "running", None),
    ] {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_bookmark, created_at) values (?,?,?,?,1,'main','prompt',?,?,'model-x',?,?)")
                .bind(id).bind(issue).bind(repo).bind(agent)
                .bind(directory.join("runs").join(id.to_string()).to_str().unwrap())
                .bind(status).bind(bookmark).bind(now)
                .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'changes_requested','Fix the date field.',?)")
            .bind(Uuid::now_v7()).bind(issue).bind(head).bind(review_run).bind(now)
            .execute(&db.pool).await.unwrap();
    sqlx::query("update issues set current_run_id = ? where id = ?")
        .bind(head)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    (directory, engine, running)
}

/// Finish `run` with `verdict` and the completion `value`, and read it back.
async fn complete(engine: &Engine, run: Uuid, verdict: &str, value: Value) -> Run {
    super::record_turn_result(engine, run, Some(verdict), None).await;
    engine.complete_run(run, completion(value)).await.unwrap();
    RunService::new(&engine.db).get(run).await.unwrap()
}

#[tokio::test]
async fn a_published_head_gets_the_counts_of_its_diff() {
    let (directory, engine, turn) = one_more_turn("size-diff", "Developer").await;
    let run = complete(
        &engine,
        turn,
        "done",
        json!({ "status": "succeeded", "body": "Fixed the date field.", "diff": PATCH, "commit": "abc123" }),
    )
    .await;
    assert!(run.head_bookmark.is_some(), "the turn published a head");
    assert_eq!((run.additions, run.deletions), (Some(3), Some(1)));
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_published_head_gets_the_runners_counts_when_it_sent_them() {
    let (directory, engine, turn) = one_more_turn("size-reported", "Developer").await;
    let run = complete(
        &engine,
        turn,
        "done",
        json!({
            "status": "succeeded",
            "body": "Fixed the date field.",
            "diff": PATCH,
            "commit": "abc123",
            "additions": 43,
            "deletions": 1,
        }),
    )
    .await;
    assert!(run.head_bookmark.is_some(), "the turn published a head");
    assert_eq!(
        (run.additions, run.deletions),
        (Some(43), Some(1)),
        "the runner counted the uncut diff"
    );
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_published_head_with_neither_counts_nor_a_diff_records_nothing() {
    let (directory, engine, turn) = one_more_turn("size-empty", "Developer").await;
    let run = complete(
        &engine,
        turn,
        "done",
        json!({ "status": "succeeded", "body": "Fixed the date field.", "commit": "abc123" }),
    )
    .await;
    assert!(run.head_bookmark.is_some(), "the turn published a head");
    assert_eq!(
        (run.additions, run.deletions),
        (None, None),
        "nothing to count is not +0 −0"
    );
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_turn_without_a_commit_records_no_counts() {
    let (directory, engine, turn) = one_more_turn("size-nocommit", "Developer").await;
    let run = complete(
        &engine,
        turn,
        "done",
        json!({
            "status": "succeeded",
            "body": "Nothing to change.",
            "diff": PATCH,
            "additions": 43,
            "deletions": 1,
        }),
    )
    .await;
    assert!(run.head_bookmark.is_none(), "the turn published no head");
    assert_eq!((run.additions, run.deletions), (None, None));
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_review_records_no_counts_even_with_the_tasks_diff() {
    let (directory, engine, turn) = one_more_turn("size-review", "Reviewer").await;
    let run = complete(
        &engine,
        turn,
        "approved",
        json!({
            "status": "succeeded",
            "body": "Looks right.",
            "diff": PATCH,
            "commit": "abc123",
            "additions": 43,
            "deletions": 1,
        }),
    )
    .await;
    assert!(run.head_bookmark.is_none(), "a review publishes no head");
    assert_eq!((run.additions, run.deletions), (None, None));
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_failed_run_records_no_counts() {
    let (directory, engine, turn) = one_more_turn("size-failed", "Developer").await;
    super::record_turn_result(&engine, turn, Some("done"), None).await;
    engine
        .complete_run(
            turn,
            completion(json!({
                "status": "failed",
                "exit_code": 1,
                "error": "the harness quit",
                "body": "Half done.",
                "diff": PATCH,
                "commit": "abc123",
                "additions": 43,
                "deletions": 1,
            })),
        )
        .await
        .unwrap();
    let run = RunService::new(&engine.db).get(turn).await.unwrap();
    assert!(
        run.head_bookmark.is_none(),
        "a failed run publishes no head"
    );
    assert_eq!((run.additions, run.deletions), (None, None));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_runners_counts_win_when_it_sent_both() {
    let payload = completion(
        json!({ "status": "succeeded", "diff": PATCH, "additions": 43, "deletions": 1 }),
    );
    assert_eq!(
        diff_size(&payload, &summarize(PATCH)),
        Some(DiffSize {
            additions: 43,
            deletions: 1
        })
    );
}

#[test]
fn the_received_diff_is_counted_when_the_runner_sent_no_counts() {
    let payload = completion(json!({ "status": "succeeded", "diff": PATCH, "additions": 43 }));
    assert_eq!(
        diff_size(&payload, &summarize(PATCH)),
        Some(DiffSize {
            additions: 3,
            deletions: 1
        }),
        "one count alone is not the runner's count"
    );
}

#[test]
fn no_counts_and_no_diff_is_no_size() {
    let payload = completion(json!({ "status": "succeeded" }));
    assert_eq!(diff_size(&payload, &summarize("")), None);
}
