//! `read_agent_activity`: the person tool reads the same lines as the app's
//! Activity log, finds the agent by name, and refuses an agent outside the
//! workspace and a workspace the caller is not a member of.

use crate::db::Db;
use crate::engine::Engine;
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use serde_json::{json, Value};
use std::{env, fs};
use uuid::Uuid;

const STARTED: &str = "2026-12-11T10:00:00+00:00";
const FINISHED: &str = "2026-12-11T10:10:00+00:00";

/// `run_call` as `handle` makes it, after the tool is found and its
/// arguments are validated.
async fn call(engine: &Engine, arguments: Value) -> anyhow::Result<Value> {
    let tool = tools::find(Kind::Person, "read_agent_activity", false)
        .expect("read_agent_activity is a person tool");
    let args = tools::validate(tool, Some(&arguments)).unwrap();
    let caller = Caller::Person {
        user: engine.db.local_user_id().await.unwrap(),
    };
    run_call(
        engine,
        &caller,
        "read_agent_activity",
        &args,
        &mut Touched::default(),
    )
    .await
}

/// An agent in `workspace` with one finished turn on EX-1 there.
async fn agent_with_a_turn(db: &Db, workspace: Uuid, name: &str, key: &str) -> (Uuid, Uuid) {
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(name).bind(STARTED).bind(STARTED).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,1,'Build the site','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(key).bind(STARTED).bind(STARTED).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, started_at, finished_at, summary, created_at) values (?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?,?,'Built it',?)")
        .bind(run).bind(issue).bind(agent).bind(STARTED).bind(FINISHED).bind(STARTED).execute(&db.pool).await.unwrap();
    (agent, run)
}

#[tokio::test]
async fn read_agent_activity_reads_the_log_and_refuses_outside_the_workspace() {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-activity-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let other = Uuid::now_v7();
    // Made after the seeded workspace, so that one stays the default.
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(other)
    .bind("9999-01-01T00:00:00+00:00")
    .execute(&db.pool)
    .await
    .unwrap();
    let (_, run) = agent_with_a_turn(&db, workspace, "Builder", "EX-1").await;
    let (stranger, _) = agent_with_a_turn(&db, other, "Stranger", "OT-1").await;
    let engine = Engine::new(db);

    let by_name = call(&engine, json!({ "agent": "Builder" })).await.unwrap();
    let foreign = call(&engine, json!({ "agent": stranger.to_string() })).await;
    let not_member = call(
        &engine,
        json!({ "agent": stranger.to_string(), "workspace": other.to_string() }),
    )
    .await;
    let _ = fs::remove_dir_all(&directory);

    assert_eq!(
        by_name,
        json!({
            "lines": [
                { "at": FINISHED, "kind": "finished", "text": "Finished: Built it", "task": "EX-1", "run": run },
                { "at": STARTED, "kind": "picked_up", "text": "Picked up EX-1: Build the site", "task": "EX-1", "run": run },
            ],
            "more": false,
        })
    );
    let foreign = foreign.unwrap_err().to_string();
    assert!(foreign.contains("no such agent"), "{foreign}");
    let not_member = not_member.unwrap_err().to_string();
    assert!(not_member.contains("not a member"), "{not_member}");
}
