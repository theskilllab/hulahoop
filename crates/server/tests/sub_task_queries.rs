//! One request lists tasks with their sub-tasks nested and in order, and the
//! number of database statements it runs does not grow with the number of
//! parents. Alone in its binary: it installs a global `tracing` subscriber
//! that counts the statements sqlx logs under the target `sqlx::query`.

use async_graphql::Request;
use chrono::{Duration as Minutes, Utc};
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use std::{env, fs};
use tokio::time;
use tracing::{subscriber, Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::registry;
use uuid::Uuid;

static STATEMENTS: AtomicUsize = AtomicUsize::new(0);

/// Counts every event sqlx logs for a statement it ran.
struct CountStatements;

impl<S: Subscriber> Layer<S> for CountStatements {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "sqlx::query" {
            STATEMENTS.fetch_add(1, Ordering::SeqCst);
        }
    }
}

const NESTED: &str =
    "{ issues(workspaceId: \"WS\", topLevel: true) { key title subTasks { key title status } } }";

/// Files `parents` parents, each with two sub-tasks, by SQL.
async fn file(db: &Db, workspace: Uuid, from: i64, parents: i64) {
    let insert = |id: Uuid, number: i64, title: String| {
        let at = Utc::now() + Minutes::seconds(number);
        sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,'backlog',?,?)")
            .bind(id).bind(workspace).bind(format!("TSK-{number}")).bind(number).bind(title).bind(at).bind(at)
            .execute(&db.pool)
    };
    for n in 0..parents {
        let number = (from + n) * 3;
        let parent = Uuid::now_v7();
        insert(parent, number, format!("Parent {number}"))
            .await
            .unwrap();
        for (position, offset) in [(0, 2), (1, 1)] {
            let child = Uuid::now_v7();
            insert(
                child,
                number + offset,
                format!("Part {position} of {number}"),
            )
            .await
            .unwrap();
            sqlx::query("insert into issue_links (issue_id, linked_id, kind, position, created_at) values (?, ?, 'part_of', ?, ?)")
                .bind(child).bind(parent).bind(position).bind(Utc::now())
                .execute(&db.pool).await.unwrap();
        }
    }
}

/// Runs the nested list and returns it with the statements it cost.
async fn count(engine: &Arc<Engine>, workspace: Uuid) -> (Value, usize) {
    // Writes wake the change watcher, which reads after them; let it finish.
    time::sleep(Duration::from_millis(500)).await;
    let owner = engine.db.local_user_id().await.unwrap();
    let schema = gql::build_schema(engine.clone());
    let query = NESTED.replace("WS", &workspace.to_string());
    let before = STATEMENTS.load(Ordering::SeqCst);
    let response = schema
        .execute(Request::new(query).data(CurrentUser { id: owner }))
        .await;
    let spent = STATEMENTS.load(Ordering::SeqCst) - before;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    (response.data.into_json().unwrap(), spent)
}

fn check_nested(data: &Value, parents: usize) {
    let issues = data["issues"].as_array().unwrap();
    assert_eq!(issues.len(), parents, "only parents at the top: {data}");
    for parent in issues {
        let title = parent["title"].as_str().unwrap();
        let number = title.trim_start_matches("Parent ");
        let parts: Vec<&str> = parent["subTasks"]
            .as_array()
            .unwrap_or_else(|| panic!("no subTasks: {parent}"))
            .iter()
            .map(|t| t["title"].as_str().unwrap())
            .collect();
        assert_eq!(
            parts,
            vec![format!("Part 0 of {number}"), format!("Part 1 of {number}")],
            "in position order, not filing order: {parent}"
        );
        assert_eq!(parent["subTasks"][0]["status"], "backlog");
    }
}

#[tokio::test]
async fn the_nested_list_costs_the_same_statements_for_3_parents_as_for_30() {
    subscriber::set_global_default(registry().with(CountStatements))
        .expect("the only subscriber in this binary");
    let dir = env::temp_dir().join(format!("hulahoop-sub-task-queries-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let engine = Arc::new(Engine::new(db));

    file(&engine.db, workspace, 1, 3).await;
    let (data, few) = count(&engine, workspace).await;
    check_nested(&data, 3);

    file(&engine.db, workspace, 4, 27).await;
    let (data, many) = count(&engine, workspace).await;
    check_nested(&data, 30);

    assert!(
        few > 0,
        "sqlx logged no statement: the count measures nothing"
    );
    assert_eq!(few, many, "statements for 3 parents and for 30");
    let _ = fs::remove_dir_all(&dir);
}
