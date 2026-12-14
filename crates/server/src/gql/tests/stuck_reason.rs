//! `Issue.stuckReason`: the decision model's reading of the failed run whose
//! note is pinned on a blocked task, as the Inbox row shows it (plan D9).

use crate::db::Db;
use crate::decision;
use crate::engine::{Engine, RunCompletion};
use crate::gql::testing::schema_as_owner;
use crate::services::IssueService;
use chrono::Utc;
use hulahoop_core::AuthorType;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

const MODEL: &str = "typesafe/jev-1.14";
const QUOTE: &str = "CONFLICT (content): Merge conflict in Cargo.lock";

/// A blocked task whose failed run's note is pinned, as the server leaves
/// one with no decision model connected.
struct Blocked {
    directory: PathBuf,
    engine: Arc<Engine>,
    issue: Uuid,
    run: Uuid,
}

impl Drop for Blocked {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn blocked() -> Blocked {
    let directory = env::temp_dir().join(format!("hulahoop-gql-stuck-{}", Uuid::now_v7()));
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
    let completion: RunCompletion =
        serde_json::from_value(json!({ "status": "failed", "error": "setup failed" })).unwrap();
    engine.complete_run(run, completion).await.unwrap();
    let status = IssueService::new(&engine.db)
        .get(issue)
        .await
        .unwrap()
        .status;
    assert_eq!(status, "blocked");
    Blocked {
        directory,
        engine,
        issue,
        run,
    }
}

impl Blocked {
    /// Stores a reading for the run, as `read_stuck` would.
    async fn read(&self) {
        sqlx::query("insert into run_readings (run_id, cause, quote, quote_from, action, model, probability, created_at) values (?, 'conflict', ?, 'setup_log', 'resume', ?, 0.91, ?)")
            .bind(self.run)
            .bind(QUOTE)
            .bind(MODEL)
            .bind(Utc::now().to_rfc3339())
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn stuck_reason(&self) -> Value {
        let schema = schema_as_owner(self.engine.clone()).await;
        let query = format!(
            r#"{{ issue(id: "{}") {{ stuckReason {{ text quote quoteFrom action reader probability }} }} }}"#,
            self.issue
        );
        let response = schema.execute(query).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()["issue"]["stuckReason"].clone()
    }
}

/// A blocked task whose pinned note belongs to a run with a reading gives
/// the cause sentence, the quoted line, the action and who read it.
#[tokio::test]
async fn a_blocked_task_with_a_reading_gives_its_stuck_reason() {
    let task = blocked().await;
    task.read().await;

    let reason = task.stuck_reason().await;

    assert_eq!(
        reason,
        json!({
            "text": "A file was left in a version-control conflict.",
            "quote": QUOTE,
            "quoteFrom": "setup_log",
            "action": "Resume the task to run the turn again.",
            "reader": decision::short_name(MODEL),
            "probability": 0.91,
        })
    );
}

/// With no reading, as with no decision model, there is no reason.
#[tokio::test]
async fn a_blocked_task_without_a_reading_has_no_stuck_reason() {
    let task = blocked().await;
    // The table exists, so null is the resolver's answer, not an error.
    let readings: i64 = sqlx::query_scalar("select count(*) from run_readings")
        .fetch_one(&task.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(readings, 0);

    assert!(task.stuck_reason().await.is_null());
}

/// Resumed, the task is no longer stuck, so the reason goes with the pin.
#[tokio::test]
async fn a_resumed_task_has_no_stuck_reason() {
    let task = blocked().await;
    task.read().await;
    assert!(!task.stuck_reason().await.is_null());

    task.engine.resume_issue(task.issue, "").await.unwrap();

    assert!(task.stuck_reason().await.is_null());
}

/// A newer pinned note that is not the failed run's replaces the reason.
#[tokio::test]
async fn a_replaced_pin_has_no_stuck_reason() {
    let task = blocked().await;
    task.read().await;
    assert!(!task.stuck_reason().await.is_null());

    task.engine
        .comment_on_run(
            task.issue,
            AuthorType::Server,
            None,
            "The task reached its turn limit.",
            true,
            None,
        )
        .await
        .unwrap();

    assert!(task.stuck_reason().await.is_null());
}
