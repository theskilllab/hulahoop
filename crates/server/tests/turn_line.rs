//! Backend acceptance tests for the task panel's turn line: the task says which
//! turn its status is on (`turnNumber`) and how many turns the status may take
//! (`turnLimit`), so the page only has to word them.

use hulahoop_core::IssueStatus;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql::build_schema;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

struct Fixture {
    engine: Arc<Engine>,
    workspace: Uuid,
    developer: Uuid,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture(name: &str, doc: &str) -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-{name}-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let engine = Arc::new(Engine::new(db));
    engine.set_workflow(workspace, doc).await.unwrap();
    let developer = create_agent(&engine, workspace, "Developer").await;
    create_agent(&engine, workspace, "Reviewer").await;
    Fixture {
        engine,
        workspace,
        developer,
        dir,
    }
}

async fn create_agent(engine: &Engine, workspace: Uuid, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?, ?, ?, 'pi', 'model-x', ?, ?)")
        .bind(id)
        .bind(workspace)
        .bind(name)
        .bind(&now)
        .bind(&now)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    id
}

async fn run(f: &Fixture, query: String) -> Value {
    let owner = f.engine.db.local_user_id().await.unwrap();
    let request = async_graphql::Request::new(query).data(CurrentUser { id: owner });
    let response = build_schema(f.engine.clone()).execute(request).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().unwrap()
}

/// A task In progress, owed turns by Developer then Reviewer, with `served`
/// already taken and `turns_used` spent.
async fn in_progress(f: &Fixture, served: &[Uuid], turns_used: i64) -> Uuid {
    let w = f.workspace;
    let d = run(
        f,
        format!(
            r#"mutation {{ createIssue(workspaceId: "{w}", title: "Turns", body: "") {{ id }} }}"#
        ),
    )
    .await;
    let task: Uuid = d["createIssue"]["id"].as_str().unwrap().parse().unwrap();
    let served: Vec<String> = served.iter().map(Uuid::to_string).collect();
    sqlx::query("update issues set status = 'in_progress', turn_queue = '[\"Developer\",\"Reviewer\"]', turn_served = ?, turns_used = ? where id = ?")
        .bind(json!(served).to_string())
        .bind(turns_used)
        .bind(task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    task
}

/// A run of `agent` on the task, in `status` (`running`, `succeeded`, ...).
async fn add_run(f: &Fixture, task: Uuid, agent: Uuid, status: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp',?,'model-x',?)")
        .bind(id)
        .bind(task)
        .bind(agent)
        .bind(status)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    id
}

async fn set_run_status(f: &Fixture, run: Uuid, status: &str) {
    sqlx::query("update runs set status = ? where id = ?")
        .bind(status)
        .bind(run)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
}

/// The task's `turnNumber` and `turnLimit`, as the task panel reads them.
async fn turn_line(f: &Fixture, task: Uuid) -> Value {
    let d = run(
        f,
        format!(r#"{{ issue(id: "{task}") {{ turnNumber turnLimit }} }}"#),
    )
    .await;
    d["issue"].clone()
}

// Done when 1: during a task's first run the line says "1st turn".
#[tokio::test]
async fn the_first_run_is_turn_one_while_it_works() {
    let f = fixture("turn-line-first", DOC).await;
    // A dispatched run spends its turn when it is created.
    let task = in_progress(&f, &[], 1).await;
    add_run(&f, task, f.developer, "running").await;

    let line = turn_line(&f, task).await;
    assert_eq!(line["turnNumber"], 1, "{line}");
}

// Done when 2: between the first and second run it says "2nd turn".
#[tokio::test]
async fn between_the_first_and_second_run_it_is_turn_two() {
    let f = fixture("turn-line-between", DOC).await;
    let task = in_progress(&f, &[f.developer], 1).await;
    let first = add_run(&f, task, f.developer, "running").await;
    assert_eq!(turn_line(&f, task).await["turnNumber"], 1);

    set_run_status(&f, first, "succeeded").await;
    let line = turn_line(&f, task).await;
    assert_eq!(line["turnNumber"], 2, "the Reviewer is still owed: {line}");
}

// Done when 3: the 4th and 5th turns, against a limit of 6.
#[tokio::test]
async fn the_number_follows_the_turns_used_up_to_the_limit() {
    let f = fixture("turn-line-later", DOC).await;
    let task = in_progress(&f, &[f.developer], 3).await;
    let line = turn_line(&f, task).await;
    assert_eq!(line, json!({ "turnNumber": 4, "turnLimit": 6 }));

    let run = add_run(&f, task, f.developer, "queued").await;
    sqlx::query("update issues set turns_used = 5 where id = ?")
        .bind(task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let line = turn_line(&f, task).await;
    assert_eq!(line, json!({ "turnNumber": 5, "turnLimit": 6 }), "{run}");
}

#[tokio::test]
async fn the_limit_is_the_status_own_turns_line() {
    let doc = DOC.replace(
        "## In progress\n\nUsers:",
        "## In progress\n\nTurns: 3\n\nUsers:",
    );
    let f = fixture("turn-line-limit", &doc).await;
    let task = in_progress(&f, &[], 0).await;
    assert_eq!(turn_line(&f, task).await["turnLimit"], 3);
}

#[tokio::test]
async fn the_limit_is_the_document_default_without_an_override() {
    let f = fixture("turn-line-default", DOC).await;
    let task = in_progress(&f, &[], 0).await;
    let line = turn_line(&f, task).await;
    assert_eq!(line, json!({ "turnNumber": 1, "turnLimit": 6 }));
}

// Plan R5: a blocked task shows no line.
#[tokio::test]
async fn a_blocked_task_has_no_turn_number() {
    let f = fixture("turn-line-blocked", DOC).await;
    let task = in_progress(&f, &[f.developer], 1).await;
    add_run(&f, task, f.developer, "succeeded").await;
    assert_eq!(turn_line(&f, task).await["turnNumber"], 2);

    f.engine.move_to(task, IssueStatus::Blocked).await.unwrap();
    let line = turn_line(&f, task).await;
    assert!(line["turnNumber"].is_null(), "{line}");
}

// Plan decision 4: no run and nobody owed a turn, so no line.
#[tokio::test]
async fn a_task_owed_no_turn_and_with_no_run_has_no_turn_number() {
    let f = fixture("turn-line-served", DOC).await;
    let reviewer: Uuid = sqlx::query_scalar("select id from agents where name = 'Reviewer'")
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    let task = in_progress(&f, &[f.developer, reviewer], 2).await;
    let line = turn_line(&f, task).await;
    assert!(line["turnNumber"].is_null(), "{line}");
}
