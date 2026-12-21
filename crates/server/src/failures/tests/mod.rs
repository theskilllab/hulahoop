//! Every way a run fails is read, and the reading's remedy happens within
//! its bound: with a decision model connected and with none.

use crate::decisions::tests::{choice, stage, Stage, KEY};
use crate::decisions::Decision;
use crate::engine::RunCompletion;
use crate::model::Run;
use crate::services::{DecisionService, RunService};
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use std::fs;
use std::time::Duration as StdDuration;
use std::time::Instant;
use uuid::Uuid;

mod evidence;
mod kind;
mod over_allowance;
mod remedies;
mod times;
mod ways;

/// A run of the stage's task: who ran it and how it stands.
#[derive(Debug, sqlx::FromRow)]
struct RunRow {
    id: Uuid,
    agent_id: Uuid,
    status: String,
    not_before: Option<String>,
    memory_floor_bytes: Option<i64>,
}

/// A remedy Hulahoop applied to a failed run.
#[derive(Debug, sqlx::FromRow)]
struct RemedyRow {
    run_id: Uuid,
    reading: String,
    source: String,
    remedy: String,
    decision_id: Option<Uuid>,
    next_run_id: Option<Uuid>,
}

/// The decision-model stage, with a task that can start runs: its
/// repository onboarded and its agents through preflight there.
async fn ready(tag: &str) -> Stage {
    let stage = stage(&format!("failures-{tag}")).await;
    let pool = &stage.engine.db.pool;
    let repo: Uuid = sqlx::query_scalar("select repo_id from runs where id = ?")
        .bind(stage.run)
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("update repos set onboarded_at = '2026-01-01T00:00:00Z' where id = ?")
        .bind(repo)
        .execute(pool)
        .await
        .unwrap();
    let agents: Vec<Uuid> = sqlx::query_scalar("select id from agents")
        .fetch_all(pool)
        .await
        .unwrap();
    for agent in agents {
        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
            .bind(agent)
            .bind(repo)
            .bind(Utc::now().to_rfc3339())
            .execute(pool)
            .await
            .unwrap();
    }
    stage
}

/// Every run of the stage's task, oldest first.
async fn runs(stage: &Stage) -> Vec<RunRow> {
    sqlx::query_as(
        "select id, agent_id, status, not_before, memory_floor_bytes from runs where issue_id = ? order by created_at, rowid",
    )
    .bind(stage.issue)
    .fetch_all(&stage.engine.db.pool)
    .await
    .unwrap()
}

/// The runs started after the stage's own.
async fn later_runs(stage: &Stage) -> Vec<RunRow> {
    runs(stage)
        .await
        .into_iter()
        .filter(|run| run.id != stage.run)
        .collect()
}

async fn remedies(stage: &Stage) -> Vec<RemedyRow> {
    sqlx::query_as(
        "select run_id, reading, source, remedy, decision_id, next_run_id from run_remedies where issue_id = ? order by created_at, rowid",
    )
    .bind(stage.issue)
    .fetch_all(&stage.engine.db.pool)
    .await
    .unwrap()
}

async fn turns_used(stage: &Stage) -> i64 {
    sqlx::query_scalar("select turns_used from issues where id = ?")
        .bind(stage.issue)
        .fetch_one(&stage.engine.db.pool)
        .await
        .unwrap()
}

/// Every comment the server wrote on the task, oldest first.
async fn server_comments(stage: &Stage) -> Vec<String> {
    sqlx::query_scalar(
        "select body from comments where issue_id = ? and author_type = 'server' order by rowid",
    )
    .bind(stage.issue)
    .fetch_all(&stage.engine.db.pool)
    .await
    .unwrap()
}

/// The runs on the task that count as attempts at the work.
async fn attempts(stage: &Stage) -> i64 {
    RunService::new(&stage.engine.db)
        .attempts_since(stage.issue, "1970-01-01T00:00:00Z")
        .await
        .unwrap()
}

/// A runner claims `run` and reports `completion` for it.
async fn claim_and_finish(stage: &Stage, run: Uuid, completion: Value) -> Run {
    sqlx::query("update runs set status = 'running', started_at = ? where id = ?")
        .bind(Utc::now().to_rfc3339())
        .bind(run)
        .execute(&stage.engine.db.pool)
        .await
        .unwrap();
    let completion: RunCompletion = serde_json::from_value(completion).unwrap();
    stage.engine.complete_run(run, completion).await.unwrap()
}

/// The one run started after the stage's own; fails when there is not
/// exactly one.
async fn the_remedy_run(stage: &Stage) -> RunRow {
    let mut later = later_runs(stage).await;
    assert_eq!(later.len(), 1, "one run started again: {later:?}");
    later.remove(0)
}

/// How far from now `not_before` is, in seconds.
fn seconds_from_now(not_before: Option<&str>) -> i64 {
    let at: DateTime<Utc> = DateTime::parse_from_rfc3339(not_before.expect("the run is held"))
        .unwrap()
        .into();
    (at - Utc::now()).num_seconds()
}

/// The decisions of kind `failure` stored for `run`.
async fn failure_rows(stage: &Stage, run: Uuid) -> Vec<Decision> {
    DecisionService::new(&stage.engine.db)
        .of_run(run)
        .await
        .unwrap()
        .into_iter()
        .filter(|decision| decision.kind == "failure")
        .collect()
}

/// The requests to the model that asked the `failure` question. A run handed
/// to a person is also asked why it is stuck, in a request of its own.
fn failure_requests(stage: &Stage) -> Vec<Value> {
    stage
        .fake
        .lock()
        .unwrap()
        .asked
        .iter()
        .filter(|body| body["questions"].get("failure").is_some())
        .cloned()
        .collect()
}

/// The harness's own expired-session ending, as the runner reports it.
fn session_expired() -> Value {
    json!({
        "status": "failed",
        "error": "authentication_failed: the session has expired",
        "session_expired": true,
    })
}

/// The runner's own report that it stopped a queued run for memory.
fn out_of_memory() -> Value {
    json!({
        "status": "failed",
        "error": "Reworded: the runner made room on the host by stopping this run (9 GB in use).",
        "stop_kind": "memory_queued",
        "peakMemoryBytes": 4_000_000_000_i64,
    })
}

/// How the runner reports that the repository's setup command failed.
fn setup_failed() -> Value {
    json!({
        "status": "failed",
        "error": "Reworded: preparing the checkout failed with exit status 1: `pnpm install --frozen-lockfile`\nERR_PNPM_LOCKFILE_BREAKING_CHANGE  Lockfile is broken",
        "stop_kind": "setup",
    })
}
