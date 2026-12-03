//! `/internal/runs/{id}/complete` takes every completion the runner trims
//! to the core limits, and refuses only what is past them.

use super::{router, ApiState};
use crate::db::Db;
use crate::engine::Engine;
use crate::services::RunService;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

struct Served {
    base: String,
    run: Uuid,
    engine: Arc<Engine>,
    directory: PathBuf,
}

async fn served() -> Served {
    let directory = env::temp_dir().join(format!("hulahoop-size-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'SZ-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'agent-1','pi','m',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    let artifacts = directory.join(run.to_string());
    fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt',?,'running','m',?)")
            .bind(run).bind(issue).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(&db.pool).await.unwrap();
    let mut engine = Engine::new(db);
    engine.pi_bin = directory.join("no-pi");
    let engine = Arc::new(engine);
    let state = Arc::new(ApiState {
        engine: engine.clone(),
        token: "runner-token".into(),
        runner_id_default: "runner".into(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router(state)).await;
    });
    Served {
        base,
        run,
        engine,
        directory,
    }
}

async fn complete(served: &Served, body: Value) -> u16 {
    reqwest::Client::new()
        .post(format!(
            "{}/internal/runs/{}/complete",
            served.base, served.run
        ))
        .header("authorization", "Bearer runner-token")
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// A completion over axum's 2 MiB default, as a trimmed one can be, is
/// recorded with a summary that is cut and says so.
#[tokio::test]
async fn a_completion_over_two_mebibytes_is_recorded_with_a_trimmed_summary() {
    let served = served().await;
    let body = "x".repeat(3 * 1024 * 1024);
    let status = complete(&served, json!({"status": "succeeded", "body": body})).await;
    assert_eq!(status, 200);
    let run = RunService::new(&served.engine.db)
        .get(served.run)
        .await
        .unwrap();
    assert_eq!(run.status, "succeeded");
    let summary = run.summary.expect("a summary is stored");
    assert!(summary.chars().count() < 8_200, "{}", summary.len());
    assert!(summary.contains("summary trimmed"), "the cut says so");
    let _ = fs::remove_dir_all(&served.directory);
}

/// A summary that fits is stored whole, with no note.
#[tokio::test]
async fn a_short_summary_carries_no_trimmed_note() {
    let served = served().await;
    let status = complete(&served, json!({"status": "succeeded", "body": "All done."})).await;
    assert_eq!(status, 200);
    let run = RunService::new(&served.engine.db)
        .get(served.run)
        .await
        .unwrap();
    assert_eq!(run.summary.as_deref(), Some("All done."));
    let _ = fs::remove_dir_all(&served.directory);
}

/// The route has a limit of its own: past it, a request is refused.
#[tokio::test]
async fn a_completion_past_the_route_limit_is_refused() {
    let served = served().await;
    let body = "x".repeat(hulahoop_core::COMPLETION_BODY_LIMIT + 1024 * 1024);
    let status = complete(&served, json!({"status": "succeeded", "body": body})).await;
    assert_eq!(status, 413);
    let _ = fs::remove_dir_all(&served.directory);
}
