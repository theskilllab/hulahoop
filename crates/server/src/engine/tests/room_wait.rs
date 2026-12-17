//! A light run that waits for build room keeps heartbeating, and the
//! dead-run sweep judges it by its heartbeat, not by how long it has run.

use super::repo_less::{fixture, task};
use super::Engine;
use crate::services::RunService;
use chrono::{Duration, Utc};
use std::fs;
use uuid::Uuid;

/// Makes `run` a light run that started three hours ago and asked for
/// build room an hour ago, still waiting.
async fn waiting_for_room(engine: &Engine, run: Uuid) {
    let now = Utc::now();
    sqlx::query(
        "update runs set status = 'running', started_at = ?, allowance_bytes = ?, room_asked_at = ?, room_granted_at = null where id = ?",
    )
    .bind((now - Duration::hours(3)).to_rfc3339())
    .bind(1_i64 << 30)
    .bind((now - Duration::hours(1)).to_rfc3339())
    .bind(run)
    .execute(&engine.db.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_run_waiting_for_room_that_heartbeats_is_not_reaped() {
    let (directory, engine, workspace, developer) = fixture("room-wait-alive").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap()
        .id;
    waiting_for_room(&engine, run).await;
    engine.heartbeat(run, None, None).await.unwrap();

    let dead = engine.reap_dead_runs().await.unwrap();

    assert!(
        dead.is_empty(),
        "{:?}",
        dead.iter().map(|run| run.id).collect::<Vec<_>>()
    );
    let read = RunService::new(&engine.db).get(run).await.unwrap();
    assert_eq!(read.status, "running");
    assert!(read.waits_for_room(), "still waiting");
    let _ = fs::remove_dir_all(directory);
}
