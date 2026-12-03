//! Backend acceptance tests for the Inbox: the task list carries the pinned
//! comment with its author, so the Inbox can tell an agent's question from the
//! reason the server stopped a task without opening each task.

use hulahoop_core::{AuthorType, IssueStatus};
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql::build_schema;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

struct Fixture {
    engine: Arc<Engine>,
    workspace: Uuid,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture(name: &str) -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-{name}-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    Fixture {
        engine: Arc::new(Engine::new(db)),
        workspace,
        dir,
    }
}

async fn run(f: &Fixture, query: String) -> Value {
    let owner = f.engine.db.local_user_id().await.unwrap();
    let request = async_graphql::Request::new(query).data(CurrentUser { id: owner });
    let response = build_schema(f.engine.clone()).execute(request).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().unwrap()
}

async fn create_task(f: &Fixture, title: &str) -> Uuid {
    let w = f.workspace;
    let d = run(
        f,
        format!(
            r#"mutation {{ createIssue(workspaceId: "{w}", title: "{title}", body: "") {{ id }} }}"#
        ),
    )
    .await;
    d["createIssue"]["id"].as_str().unwrap().parse().unwrap()
}

async fn create_agent(f: &Fixture, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?, ?, ?, 'pi', 'model-x', ?, ?)")
        .bind(id)
        .bind(f.workspace)
        .bind(name)
        .bind(&now)
        .bind(&now)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    id
}

/// The pinned comment of one task, as the task list's query reads it.
async fn pinned_in_list(f: &Fixture, task: Uuid) -> Value {
    let w = f.workspace;
    let d = run(
        f,
        format!(
            r#"{{ issues(workspaceId: "{w}") {{ id updatedAt pinnedComment {{ id author authorType body pinned createdAt }} }} }}"#
        ),
    )
    .await;
    d["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["id"] == task.to_string())
        .unwrap_or_else(|| panic!("task {task} is not in the list: {d}"))
        .clone()
}

// Criterion: a Blocked task with an agent's question is told apart in the list.
#[tokio::test]
async fn a_question_from_an_agent_is_the_pinned_comment_with_its_author() {
    let f = fixture("inbox-question").await;
    let task = create_task(&f, "Pick a database").await;
    let agent = create_agent(&f, "Architect").await;
    let agent_id = agent.to_string();
    f.engine
        .comment(
            task,
            AuthorType::Agent,
            Some(&agent_id),
            "Postgres or SQLite?",
            true,
        )
        .await
        .unwrap();
    f.engine.move_to(task, IssueStatus::Blocked).await.unwrap();

    let issue = pinned_in_list(&f, task).await;
    let pin = &issue["pinnedComment"];
    assert_eq!(pin["authorType"], "agent", "{issue}");
    assert_eq!(pin["author"], "Architect", "{issue}");
    assert_eq!(pin["body"], "Postgres or SQLite?", "{issue}");
    assert_eq!(pin["pinned"], true, "{issue}");
    assert!(issue["updatedAt"].is_string(), "{issue}");
}

// Criterion: a Blocked task with no question shows the server's reason.
#[tokio::test]
async fn a_task_the_server_stopped_pins_a_server_comment() {
    let f = fixture("inbox-stopped").await;
    let task = create_task(&f, "Runs out of turns").await;
    f.engine
        .comment(
            task,
            AuthorType::Server,
            None,
            "The task reached its turn limit.",
            true,
        )
        .await
        .unwrap();
    f.engine.move_to(task, IssueStatus::Blocked).await.unwrap();

    let issue = pinned_in_list(&f, task).await;
    assert_eq!(issue["pinnedComment"]["authorType"], "server", "{issue}");
    assert_eq!(
        issue["pinnedComment"]["body"], "The task reached its turn limit.",
        "{issue}"
    );
}

#[tokio::test]
async fn a_task_with_no_pin_has_no_pinned_comment() {
    let f = fixture("inbox-no-pin").await;
    let task = create_task(&f, "Nothing pinned").await;
    f.engine
        .comment(task, AuthorType::Human, None, "Just a note", false)
        .await
        .unwrap();

    let issue = pinned_in_list(&f, task).await;
    assert!(issue["pinnedComment"].is_null(), "{issue}");
}
