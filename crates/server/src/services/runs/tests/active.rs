//! What an update reads as active: the running runs with their task and
//! agent, and the wait reason it takes back off the queue.

use super::*;
use crate::capacity::reason::Wait;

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
    runs.set_wait(held, &said("Hulahoop is being updated", None))
        .await
        .unwrap();
    runs.set_wait(
        short,
        &said(
            "Needs 3.1 GB more memory to start",
            Some("Needs about 4.5 GB; 1.4 GB is left for it."),
        ),
    )
    .await
    .unwrap();

    runs.clear_wait_reason("Hulahoop is being updated")
        .await
        .unwrap();

    assert_eq!(runs.get(held).await.unwrap().wait_reason, None);
    let kept = runs.get(short).await.unwrap();
    assert_eq!(
        kept.wait_reason.as_deref(),
        Some("Needs 3.1 GB more memory to start")
    );
    assert_eq!(
        kept.wait_detail.as_deref(),
        Some("Needs about 4.5 GB; 1.4 GB is left for it.")
    );
}

/// A wait with its breakdown, as the claim loop writes it.
fn said(reason: &str, detail: Option<&str>) -> Wait {
    Wait {
        reason: reason.to_string(),
        detail: detail.map(str::to_string),
    }
}

/// The reason and its breakdown go together: a reason cleared, or replaced
/// by one written to every queued run, takes its breakdown with it.
#[tokio::test]
async fn a_breakdown_never_outlives_its_reason() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let queued = run(&db, issue, agent, 0, "queued", None).await;
    let detail = Some("Needs about 4.5 GB; 1.4 GB is left for it.");
    runs.set_wait(queued, &said("Needs 3.1 GB more memory to start", detail))
        .await
        .unwrap();
    assert_eq!(
        runs.get(queued).await.unwrap().wait_detail.as_deref(),
        detail
    );

    // The same reason with a new breakdown is still written.
    let newer = Some("Needs about 4.6 GB; 1.5 GB is left for it.");
    runs.set_wait(queued, &said("Needs 3.1 GB more memory to start", newer))
        .await
        .unwrap();
    assert_eq!(
        runs.get(queued).await.unwrap().wait_detail.as_deref(),
        newer
    );

    runs.set_wait_reason_for_all("All 4 run slots are in use")
        .await
        .unwrap();
    let all = runs.get(queued).await.unwrap();
    assert_eq!(
        all.wait_reason.as_deref(),
        Some("All 4 run slots are in use")
    );
    assert_eq!(all.wait_detail, None);

    runs.set_wait(queued, &said("Needs 3.1 GB more memory to start", detail))
        .await
        .unwrap();
    runs.clear_wait_reason("Needs 3.1 GB more memory to start")
        .await
        .unwrap();
    let cleared = runs.get(queued).await.unwrap();
    assert_eq!((cleared.wait_reason, cleared.wait_detail), (None, None));
}
