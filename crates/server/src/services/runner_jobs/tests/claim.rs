//! When a queued job may be claimed: a `forget_mirror` waits for the live
//! runs of its repository, a `cleanup` for the live or just-cancelled runs of
//! its task and, unless its checkout moved, for the task to be finished.

use super::*;
use crate::db::now_rfc3339;
use crate::engine::CLEANUP_MOVED;
use chrono::{Duration, Utc};

/// A task in the repository's workspace with `status`.
async fn task(db: &Db, number: i64, status: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) select ?, workspace_id, ?, ?, 'Task', ?, ?, ? from projects limit 1")
        .bind(id)
        .bind(format!("BAL-{number}"))
        .bind(number)
        .bind(status)
        .bind(&now)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn set_task_status(db: &Db, issue: Uuid, status: &str) {
    sqlx::query("update issues set status = ? where id = ?")
        .bind(status)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();
}

/// A run of `issue` in `repo` with `status`, finished at `finished_at`.
async fn run(db: &Db, issue: Uuid, repo: Uuid, status: &str, finished_at: Option<&str>) -> Uuid {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    let now = now_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) select ?, workspace_id, 'Dev', 'pi', 'model-x', ?, ? from projects limit 1")
        .bind(agent)
        .bind(&now)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, finished_at) values (?,?,?,?,1,'main','prompt','/tmp',?,'model-x',?,?)")
        .bind(run)
        .bind(issue)
        .bind(repo)
        .bind(agent)
        .bind(status)
        .bind(&now)
        .bind(finished_at)
        .execute(&db.pool)
        .await
        .unwrap();
    run
}

async fn set_run_status(db: &Db, run: Uuid, status: &str) {
    sqlx::query("update runs set status = ?, finished_at = ? where id = ?")
        .bind(status)
        .bind(now_rfc3339())
        .bind(run)
        .execute(&db.pool)
        .await
        .unwrap();
}

fn ago(minutes: i64) -> String {
    (Utc::now() - Duration::minutes(minutes)).to_rfc3339()
}

/// The id of the job a runner that does not take Lumi's questions claims.
async fn claimed(db: &Db) -> Option<Uuid> {
    RunnerJobService::new(db)
        .claim(false)
        .await
        .unwrap()
        .map(|job| job.id)
}

async fn cleanup(db: &Db, repo: Uuid, issue: Option<Uuid>, payload: Value) -> Uuid {
    RunnerJobService::new(db)
        .queue(repo, issue, "cleanup", payload)
        .await
        .unwrap()
}

#[tokio::test]
async fn forgetting_a_mirror_waits_for_a_live_run_of_its_repository() {
    let (db, repo) = repository().await;
    let issue = task(&db, 1, "in_progress").await;
    let live = run(&db, issue, repo, "queued", None).await;
    let forget = RunnerJobService::new(&db)
        .queue(repo, None, "forget_mirror", json!({}))
        .await
        .unwrap();

    assert_eq!(claimed(&db).await, None, "a queued run holds it");
    set_run_status(&db, live, "running").await;
    assert_eq!(claimed(&db).await, None, "a running run holds it");
    set_run_status(&db, live, "succeeded").await;
    assert_eq!(claimed(&db).await, Some(forget), "the run has ended");
}

#[tokio::test]
async fn a_cleanup_waits_for_a_live_run_of_its_task() {
    let (db, repo) = repository().await;
    let issue = task(&db, 1, "done").await;
    let live = run(&db, issue, repo, "running", None).await;
    let job = cleanup(&db, repo, Some(issue), json!({"reason": CLEANUP_MOVED})).await;

    assert_eq!(claimed(&db).await, None, "a running run holds it");
    set_run_status(&db, live, "succeeded").await;
    assert_eq!(claimed(&db).await, Some(job), "the run has ended");
}

#[tokio::test]
async fn a_cleanup_waits_for_a_run_of_its_task_cancelled_a_minute_ago() {
    let (db, repo) = repository().await;
    let issue = task(&db, 1, "done").await;
    let cancelled = run(&db, issue, repo, "cancelled", Some(&ago(1))).await;
    let job = cleanup(&db, repo, Some(issue), json!({"reason": CLEANUP_MOVED})).await;

    assert_eq!(
        claimed(&db).await,
        None,
        "a run cancelled a minute ago holds it"
    );
    sqlx::query("update runs set finished_at = ? where id = ?")
        .bind(ago(10))
        .bind(cancelled)
        .execute(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        claimed(&db).await,
        Some(job),
        "a run cancelled ten minutes ago no longer holds it"
    );
}

#[tokio::test]
async fn a_cleanup_that_did_not_move_waits_for_its_task_to_finish() {
    let (db, repo) = repository().await;
    let issue = task(&db, 1, "in_progress").await;
    let job = cleanup(&db, repo, Some(issue), json!({"reason": "finished"})).await;

    assert_eq!(claimed(&db).await, None, "the task is not finished");
    set_task_status(&db, issue, "cancelled").await;
    assert_eq!(
        claimed(&db).await,
        Some(job),
        "a cancelled task is finished"
    );
}

#[tokio::test]
async fn a_moved_checkout_is_cleaned_while_its_task_goes_on() {
    let (db, repo) = repository().await;
    let issue = task(&db, 1, "in_progress").await;
    let job = cleanup(&db, repo, Some(issue), json!({"reason": CLEANUP_MOVED})).await;

    assert_eq!(claimed(&db).await, Some(job));
}

#[tokio::test]
async fn a_cleanup_without_a_reason_waits_for_its_task_like_any_other() {
    let (db, repo) = repository().await;
    let issue = task(&db, 1, "in_progress").await;
    let job = cleanup(&db, repo, Some(issue), json!({})).await;

    assert_eq!(
        claimed(&db).await,
        None,
        "no reason is not `moved`: the unfinished task holds it"
    );
    set_task_status(&db, issue, "done").await;
    assert_eq!(claimed(&db).await, Some(job), "the task is done");
}

#[tokio::test]
async fn a_cleanup_without_a_task_is_claimed_only_when_it_moved() {
    let (db, repo) = repository().await;
    let held = cleanup(&db, repo, None, json!({"reason": "finished"})).await;
    assert_eq!(
        claimed(&db).await,
        None,
        "with no task, no finished task frees it"
    );

    let moved = cleanup(&db, repo, None, json!({"reason": CLEANUP_MOVED})).await;
    assert_eq!(claimed(&db).await, Some(moved));
    assert_eq!(claimed(&db).await, None, "{held} still waits");
}

#[tokio::test]
async fn a_held_job_does_not_hold_up_a_younger_one() {
    let (db, repo) = repository().await;
    let issue = task(&db, 1, "in_progress").await;
    cleanup(&db, repo, Some(issue), json!({"reason": "finished"})).await;
    let fetch = RunnerJobService::new(&db)
        .queue(repo, None, "fetch", json!({}))
        .await
        .unwrap();

    assert_eq!(claimed(&db).await, Some(fetch));
}
