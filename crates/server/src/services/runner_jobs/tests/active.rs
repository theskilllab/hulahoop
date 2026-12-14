//! What an update reads as active among the runner's jobs: those running and
//! claimed recently, with their kind and task key.

use super::*;
use chrono::{Duration, Utc};

/// A task in the repository's workspace, for a job to name.
async fn task(db: &Db, key: &str, number: i64) -> Uuid {
    let id = Uuid::now_v7();
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) select ?, workspace_id, ?, ?, 'Task', 'in_progress', ?, ? from projects limit 1")
        .bind(id)
        .bind(key)
        .bind(number)
        .bind(&now)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn claimed_at(db: &Db, job: Uuid, at: &str) {
    sqlx::query("update runner_jobs set status = 'running', claimed_at = ? where id = ?")
        .bind(at)
        .bind(job)
        .execute(&db.pool)
        .await
        .unwrap();
}

fn half_an_hour_ago() -> String {
    (Utc::now() - Duration::minutes(30)).to_rfc3339()
}

#[tokio::test]
async fn a_running_job_is_listed_with_its_kind_and_task_key() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let issue = task(&db, "BAL-7", 7).await;
    let fetch = jobs
        .queue(repo, Some(issue), "fetch", json!({}))
        .await
        .unwrap();
    claimed_at(&db, fetch, &Utc::now().to_rfc3339()).await;
    jobs.queue(repo, Some(issue), "cleanup", json!({}))
        .await
        .unwrap();

    let active = jobs.running_since(&half_an_hour_ago()).await.unwrap();

    assert_eq!(active.len(), 1, "a queued job is not active");
    assert_eq!(active[0].job, "fetch");
    assert_eq!(active[0].task.as_deref(), Some("BAL-7"));
}

#[tokio::test]
async fn a_running_job_without_a_task_names_none() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let fetch = jobs.queue(repo, None, "fetch", json!({})).await.unwrap();
    claimed_at(&db, fetch, &Utc::now().to_rfc3339()).await;

    let active = jobs.running_since(&half_an_hour_ago()).await.unwrap();

    assert_eq!(active.len(), 1);
    assert_eq!(active[0].task, None);
}

/// A job cut off by a crash stays running for ever; past the cutoff it no
/// longer counts.
#[tokio::test]
async fn a_job_claimed_before_the_cutoff_is_not_listed() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let stale = jobs.queue(repo, None, "open_pr", json!({})).await.unwrap();
    claimed_at(
        &db,
        stale,
        &(Utc::now() - Duration::minutes(40)).to_rfc3339(),
    )
    .await;
    let fresh = jobs.queue(repo, None, "fetch", json!({})).await.unwrap();
    claimed_at(
        &db,
        fresh,
        &(Utc::now() - Duration::minutes(5)).to_rfc3339(),
    )
    .await;

    let kinds: Vec<String> = jobs
        .running_since(&half_an_hour_ago())
        .await
        .unwrap()
        .into_iter()
        .map(|active| active.job)
        .collect();

    assert_eq!(kinds, ["fetch"]);
}

#[tokio::test]
async fn running_jobs_are_listed_oldest_claim_first() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let late = jobs.queue(repo, None, "fetch", json!({})).await.unwrap();
    claimed_at(&db, late, &(Utc::now() - Duration::minutes(1)).to_rfc3339()).await;
    let early = jobs.queue(repo, None, "open_pr", json!({})).await.unwrap();
    claimed_at(
        &db,
        early,
        &(Utc::now() - Duration::minutes(10)).to_rfc3339(),
    )
    .await;

    let kinds: Vec<String> = jobs
        .running_since(&half_an_hour_ago())
        .await
        .unwrap()
        .into_iter()
        .map(|active| active.job)
        .collect();

    assert_eq!(kinds, ["open_pr", "fetch"]);
}
