//! A project reports the prefix its task keys carry. A project created before
//! prefixes were required has none stored; its keys use the one its name
//! suggests, and GraphQL must say so instead of answering null.

use chrono::Utc;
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

/// A project row as an older server wrote it: `prefix` NULL.
async fn insert_project(f: &Fixture, name: &str, prefix: Option<&str>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,?,?,?)",
    )
    .bind(id)
    .bind(f.workspace)
    .bind(name)
    .bind(prefix)
    .bind(Utc::now())
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    id
}

async fn listed_prefix(f: &Fixture, project: Uuid) -> Value {
    let w = f.workspace;
    let data = run(
        f,
        format!(r#"{{ projects(workspaceId: "{w}") {{ id prefix }} }}"#),
    )
    .await;
    let row = data["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == project.to_string())
        .cloned()
        .expect("the project is listed");
    row["prefix"].clone()
}

async fn create_task(f: &Fixture, project: Uuid) -> Value {
    let data = run(
        f,
        format!(
            r#"mutation {{ createIssue(projectId: "{project}", title: "A task", body: "") {{ key projectPrefix }} }}"#
        ),
    )
    .await;
    data["createIssue"].clone()
}

// Criterion: a project row with prefix NULL and name Hulahoop answers HUL.
#[tokio::test]
async fn a_project_with_no_stored_prefix_reports_the_one_its_keys_use() {
    let f = fixture("prefix-derived").await;
    let project = insert_project(&f, "Hulahoop", None).await;

    assert_eq!(listed_prefix(&f, project).await, "HUL");
}

// Criterion: a task in that project answers projectPrefix HUL, the prefix of its key.
#[tokio::test]
async fn a_task_in_a_project_with_no_stored_prefix_reports_its_keys_prefix() {
    let f = fixture("prefix-derived-task").await;
    let project = insert_project(&f, "Hulahoop", None).await;

    let task = create_task(&f, project).await;
    assert_eq!(task["key"], "HUL-1", "the key the server mints");
    assert_eq!(task["projectPrefix"], "HUL");
}

// Criterion: a project with a stored prefix answers with the stored one.
#[tokio::test]
async fn a_project_with_a_stored_prefix_reports_it() {
    let f = fixture("prefix-stored").await;
    let project = insert_project(&f, "Hulahoop", Some("HHP")).await;

    assert_eq!(listed_prefix(&f, project).await, "HHP");

    let task = create_task(&f, project).await;
    assert_eq!(task["key"], "HHP-1");
    assert_eq!(task["projectPrefix"], "HHP");
}
