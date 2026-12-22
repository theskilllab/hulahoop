//! `Run.waitUntil` and `Run.waitDetail`: the time a held run tries again,
//! for the app to word in the person's own time, and the breakdown its
//! tooltip shows.

use crate::db::Db;
use crate::engine::Engine;
use crate::gql::testing::schema_as_owner;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::Value;
use sqlx::AssertSqlSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// A task with one queued run.
struct Queued {
    directory: PathBuf,
    engine: Arc<Engine>,
    run: Uuid,
}

impl Drop for Queued {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn queued() -> Queued {
    let directory = env::temp_dir().join(format!("hulahoop-gql-wait-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (developer, issue) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'TSK-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Arc::new(Engine::new(db));
    engine.set_workflow(workspace, DOC).await.unwrap();
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap()
        .id;
    Queued {
        directory,
        engine,
        run,
    }
}

impl Queued {
    async fn set(&self, column: &str, value: Option<String>) {
        sqlx::query(AssertSqlSafe(format!(
            "update runs set {column} = ? where id = ?"
        )))
        .bind(value)
        .bind(self.run)
        .execute(&self.engine.db.pool)
        .await
        .unwrap();
    }

    async fn read(&self) -> Value {
        let schema = schema_as_owner(self.engine.clone()).await;
        let query = format!(
            r#"{{ run(id: "{}") {{ status waitReason waitDetail waitUntil }} }}"#,
            self.run
        );
        let response = schema.execute(query).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()["run"].clone()
    }
}

fn instant(value: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value.as_str().expect("a time"))
        .unwrap()
        .with_timezone(&Utc)
}

#[tokio::test]
async fn a_held_queued_run_tells_the_app_when_it_tries_again() {
    let task = queued().await;
    let at = Utc::now() + Duration::minutes(2);
    task.set("not_before", Some(at.to_rfc3339())).await;
    task.set(
        "wait_reason",
        Some(format!(
            "Tries again at {{at:{}}}",
            at.to_rfc3339_opts(SecondsFormat::Secs, true)
        )),
    )
    .await;

    let run = task.read().await;

    assert_eq!(run["status"], "queued");
    assert_eq!(instant(&run["waitUntil"]).timestamp(), at.timestamp());
    assert!(run["waitDetail"].is_null());
}

#[tokio::test]
async fn a_queued_run_gives_its_breakdown_and_no_time_when_not_held() {
    let task = queued().await;
    task.set(
        "wait_reason",
        Some("Needs 3.1 GB more memory to start".into()),
    )
    .await;
    task.set(
        "wait_detail",
        Some("Needs about 4.5 GB; 1.4 GB is left for it.".into()),
    )
    .await;

    let run = task.read().await;

    assert_eq!(run["waitReason"], "Needs 3.1 GB more memory to start");
    assert_eq!(
        run["waitDetail"],
        "Needs about 4.5 GB; 1.4 GB is left for it."
    );
    assert!(run["waitUntil"].is_null());
}

/// Only a queued run waits: once it runs, its old hold is no time to show.
#[tokio::test]
async fn a_run_that_is_no_longer_queued_has_no_wait_time() {
    let task = queued().await;
    let at = Utc::now() + Duration::minutes(2);
    task.set("not_before", Some(at.to_rfc3339())).await;
    task.set("status", Some("running".into())).await;

    let run = task.read().await;

    assert_eq!(run["status"], "running");
    assert!(run["waitUntil"].is_null());
}
