use super::*;
use crate::capacity::reason::Wait;

/// A second task in the workspace of `like`, numbered `number`.
async fn other_task(db: &Db, like: Uuid, number: i64) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) select ?, workspace_id, ?, ?, 'Other', status, created_at, updated_at from issues where id = ?")
        .bind(id)
        .bind(format!("TSK-{number}"))
        .bind(number)
        .bind(like)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

fn wait(reason: &str) -> Wait {
    Wait {
        reason: reason.to_string(),
        detail: Some("figures".to_string()),
    }
}

#[tokio::test]
async fn a_light_claim_keeps_its_allowance_and_counts_as_light() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let light = run(&db, issue, agent, 1, "queued", None).await;
    let whole = run(
        &db,
        other_task(&db, issue, 2).await,
        agent,
        2,
        "queued",
        None,
    )
    .await;

    assert!(runs.claim_light(light, "r1", 1 << 30).await.unwrap());
    assert!(!runs.claim_light(light, "r1", 1 << 30).await.unwrap());
    assert!(runs.claim(whole, "r1").await.unwrap());
    assert_eq!(
        runs.get(light).await.unwrap().allowance_bytes,
        Some(1 << 30)
    );
    assert_eq!(runs.get(whole).await.unwrap().allowance_bytes, None);
    assert_eq!(runs.light_running_on("r1").await.unwrap(), 1);
    assert_eq!(runs.heavy_running_on("r1").await.unwrap(), 1);
    assert_eq!(runs.light_running_on("r2").await.unwrap(), 0);
}

#[tokio::test]
async fn only_a_light_run_asks_and_its_first_ask_keeps_its_place() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let light = run(&db, issue, agent, 1, "queued", None).await;
    let whole = run(
        &db,
        other_task(&db, issue, 2).await,
        agent,
        2,
        "queued",
        None,
    )
    .await;
    runs.claim_light(light, "r1", 1 << 30).await.unwrap();
    runs.claim(whole, "r1").await.unwrap();

    runs.ask_room(light).await.unwrap();
    runs.ask_room(whole).await.unwrap();
    let asked = runs.get(light).await.unwrap().room_asked_at;
    assert!(asked.is_some());
    assert_eq!(runs.get(whole).await.unwrap().room_asked_at, None);
    runs.ask_room(light).await.unwrap();
    assert_eq!(runs.get(light).await.unwrap().room_asked_at, asked);
    assert!(runs.get(light).await.unwrap().waits_for_room());

    let asking = runs.asking_on_runner("r1").await.unwrap();
    assert_eq!(asking.iter().map(|run| run.id).collect::<Vec<_>>(), [light]);
    assert!(runs.asking_on_runner("r2").await.unwrap().is_empty());
    let tasks = runs.asking_tasks("r1").await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        (tasks[0].run_id, tasks[0].issue_key.as_str()),
        (light, "TSK-1")
    );
    assert_eq!(runs.going_and_waiting().await.unwrap(), (1, 1));
}

#[tokio::test]
async fn a_grant_ends_the_wait_once() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let light = run(&db, issue, agent, 1, "queued", None).await;
    runs.claim_light(light, "r1", 1 << 30).await.unwrap();

    // Not asked yet: no wait is written.
    runs.set_room_wait(light, &wait("Needs 1.0 GB more memory to build"))
        .await
        .unwrap();
    assert_eq!(runs.get(light).await.unwrap().wait_reason, None);
    runs.ask_room(light).await.unwrap();
    runs.set_room_wait(light, &wait("Needs 1.0 GB more memory to build"))
        .await
        .unwrap();
    let read = runs.get(light).await.unwrap();
    assert_eq!(
        read.wait_reason.as_deref(),
        Some("Needs 1.0 GB more memory to build")
    );
    assert_eq!(read.wait_detail.as_deref(), Some("figures"));

    assert!(runs.grant_room(light, 5 << 30).await.unwrap());
    assert!(!runs.grant_room(light, 6 << 30).await.unwrap());
    let read = runs.get(light).await.unwrap();
    assert_eq!(read.room_memory_bytes, Some(5 << 30));
    assert!(read.room_granted_at.is_some());
    assert!(!read.waits_for_room());
    assert_eq!((read.wait_reason, read.wait_detail), (None, None));
    assert_eq!(runs.light_running_on("r1").await.unwrap(), 0);
    assert_eq!(runs.heavy_running_on("r1").await.unwrap(), 1);
    assert_eq!(runs.going_and_waiting().await.unwrap(), (1, 0));
    // A granted run waits no more.
    runs.set_room_wait(light, &wait("Behind TSK-9 in the queue"))
        .await
        .unwrap();
    assert_eq!(runs.get(light).await.unwrap().wait_reason, None);
}

#[tokio::test]
async fn the_history_given_room_leaves_out_the_runs_not_given_it() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let roomy = run(&db, issue, agent, 1, "succeeded", None).await;
    let plain = run(
        &db,
        other_task(&db, issue, 2).await,
        agent,
        2,
        "succeeded",
        None,
    )
    .await;
    for (id, memory) in [(roomy, 5_000), (plain, 100)] {
        sqlx::query("update runs set peak_memory_bytes = ?, cpu_cores = 1.0, disk_growth_bytes = 1, resource_scope = 'tree', finished_at = '2026-12-01T11:00:00+00:00' where id = ?")
            .bind(memory)
            .bind(id)
            .execute(&db.pool)
            .await
            .unwrap();
    }
    sqlx::query("update runs set room_granted_at = '2026-12-01T10:30:00+00:00' where id = ?")
        .bind(roomy)
        .execute(&db.pool)
        .await
        .unwrap();

    let all = runs
        .measured_history(None, None, false, false, 20)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    let given = runs
        .measured_history(None, None, false, true, 20)
        .await
        .unwrap();
    assert_eq!(given.iter().map(|m| m.0).collect::<Vec<_>>(), [5_000]);
}
