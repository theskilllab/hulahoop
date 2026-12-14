//! What an update reads as active: the running runs with their task and
//! agent, and the wait reason it takes back off the queue.

use super::*;

/// One more task in the workspace of `like`, with its own key and title.
async fn other_task(db: &Db, like: Uuid, key: &str, number: i64, title: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) select ?, workspace_id, ?, ?, ?, status, created_at, updated_at from issues where id = ?")
        .bind(id)
        .bind(key)
        .bind(number)
        .bind(title)
        .bind(like)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn started(db: &Db, run: Uuid, minute: u8) {
    sqlx::query("update runs set started_at = ? where id = ?")
        .bind(format!("2026-12-01T10:{minute:02}:00+00:00"))
        .bind(run)
        .execute(&db.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_running_run_is_listed_with_its_task_key_title_and_agent() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    run(&db, issue, agent, 0, "succeeded", None).await;
    let running = run(&db, issue, agent, 1, "running", None).await;
    started(&db, running, 2).await;
    let waiting = other_task(&db, issue, "TSK-2", 2, "Waiting").await;
    run(&db, waiting, agent, 3, "queued", None).await;

    let active = runs.running_with_task().await.unwrap();

    assert_eq!(active.len(), 1, "a queued and an ended run are not active");
    assert_eq!(
        (
            active[0].task.as_str(),
            active[0].title.as_str(),
            active[0].agent.as_str()
        ),
        ("TSK-1", "Task", "builder")
    );
}

#[tokio::test]
async fn running_runs_are_listed_oldest_start_first() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let later = other_task(&db, issue, "TSK-2", 2, "Later").await;
    let late = run(&db, later, agent, 0, "running", None).await;
    started(&db, late, 30).await;
    let early = run(&db, issue, agent, 1, "running", None).await;
    started(&db, early, 5).await;

    let keys: Vec<String> = runs
        .running_with_task()
        .await
        .unwrap()
        .into_iter()
        .map(|active| active.task)
        .collect();

    assert_eq!(keys, ["TSK-1", "TSK-2"]);
}

#[tokio::test]
async fn nothing_running_lists_nothing() {
    let (db, issue, agent) = task().await;
    run(&db, issue, agent, 0, "queued", None).await;
    assert!(RunService::new(&db)
        .running_with_task()
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn clearing_a_wait_reason_clears_only_that_reason_on_queued_runs() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let held = run(&db, issue, agent, 0, "queued", None).await;
    let other = other_task(&db, issue, "TSK-2", 2, "Other").await;
    let short = run(&db, other, agent, 1, "queued", None).await;
    runs.set_wait_reason(held, "Waiting for an update of Hulahoop to finish")
        .await
        .unwrap();
    runs.set_wait_reason(short, "Not enough memory")
        .await
        .unwrap();

    runs.clear_wait_reason("Waiting for an update of Hulahoop to finish")
        .await
        .unwrap();

    assert_eq!(runs.get(held).await.unwrap().wait_reason, None);
    assert_eq!(
        runs.get(short).await.unwrap().wait_reason.as_deref(),
        Some("Not enough memory")
    );
}
