//! `read_comments` says which comment each comment replies to: the agent's
//! first words of a turn a person's comment started name that comment.

use crate::db::Db;
use crate::engine::Engine;
use crate::mcp::run_tools::comments_json;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::{env, fs};
use uuid::Uuid;

#[tokio::test]
async fn read_comments_returns_replies_to() {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-first-words-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let then = Utc::now() - Duration::seconds(30);
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(then).bind(then).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'FW-1',1,'Dates','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(then).bind(then).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    let comment = engine
        .human_comment(issue, None, "Use ISO dates.")
        .await
        .unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt','/tmp','running','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(Utc::now())
        .execute(&engine.db.pool).await.unwrap();
    engine.started_by(issue, comment).await;
    engine
        .append_event(run, "first_words", json!({ "text": "ISO dates it is." }))
        .await
        .unwrap();

    let read = comments_json(&engine, issue, None).await.unwrap();

    let comments = read["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 2, "{read}");
    let person = comments
        .iter()
        .find(|c| c["body"] == "Use ISO dates.")
        .unwrap();
    assert_eq!(person["replies_to"], Value::Null, "{person}");
    let reply = comments
        .iter()
        .find(|c| c["body"] == "ISO dates it is.")
        .expect("the reply");
    assert_eq!(reply["replies_to"], json!(comment), "{reply}");
    let _ = fs::remove_dir_all(&directory);
}
