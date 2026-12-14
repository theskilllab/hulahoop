//! `agentActivity`: an agent's log over GraphQL, the service's lines as they
//! are, and a refusal for an agent asked for under a workspace the caller is
//! not a member of.

use crate::db::Db;
use crate::engine::Engine;
use crate::gql::testing::schema_as_owner;
use serde_json::{json, Value};
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const STARTED: &str = "2026-12-11T10:00:00+00:00";
const FINISHED: &str = "2026-12-11T10:10:00+00:00";

/// The log of `agent` asked for under `workspace`, or the first error.
async fn activity(engine: &Arc<Engine>, workspace: Uuid, agent: Uuid) -> Result<Value, String> {
    let query = format!(
        r#"{{ agentActivity(workspaceId: "{workspace}", agentId: "{agent}") {{ lines {{ id at kind text failed runId runStatus issueKey }} more }} }}"#
    );
    let response = schema_as_owner(engine.clone()).await.execute(query).await;
    if let Some(error) = response.errors.first() {
        return Err(error.message.clone());
    }
    Ok(response.data.into_json().unwrap()["agentActivity"].clone())
}

#[tokio::test]
async fn agent_activity_serves_the_lines_of_a_turn_to_a_member_only() {
    let directory = env::temp_dir().join(format!("hulahoop-gql-activity-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(STARTED).bind(STARTED).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,'EX-1',1,'Build the site','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(STARTED).bind(STARTED).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, started_at, finished_at, error, failure_category, created_at) values (?,?,?,1,'main','prompt','/tmp','failed','model-x',?,?,'boom','network',?)")
        .bind(run).bind(issue).bind(agent).bind(STARTED).bind(FINISHED).bind(STARTED).execute(&db.pool).await.unwrap();
    let engine = Arc::new(Engine::new(db));

    let page = activity(&engine, workspace, agent).await.unwrap();
    let elsewhere = activity(&engine, Uuid::now_v7(), agent).await;
    let _ = fs::remove_dir_all(&directory);

    let line = |id: String, at: &str, kind: &str, text: &str, failed: bool| json!({ "id": id, "at": at, "kind": kind, "text": text, "failed": failed, "runId": run, "runStatus": "failed", "issueKey": "EX-1" });
    assert_eq!(
        page,
        json!({
            "lines": [
                line(format!("{run}:end"), FINISHED, "failed", "Failed: a network request failed", true),
                line(format!("{run}:start"), STARTED, "picked_up", "Picked up EX-1: Build the site", false),
            ],
            "more": false,
        })
    );
    assert_eq!(
        elsewhere.unwrap_err(),
        "you are not a member of this workspace"
    );
}
