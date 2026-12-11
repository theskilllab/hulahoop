//! The Ready marker and a routine's Lumi: `mark_task` is asked-only, so a
//! Lumi caller that no person asked is refused before any handler runs, while
//! moving a task to To do stays open to it (the plan's D8 and D14).

use crate::db::Db;
use crate::engine::Engine;
use crate::mcp::effects::ASKED_ONLY;
use crate::mcp::lumi_caller::{LumiAsk, Origin};
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use crate::model::Issue;
use crate::tasks::NewIssue;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: Backlog\n\n## In progress\n\nUsers: human\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

struct World {
    engine: Engine,
    workspace: Uuid,
    user: Uuid,
    issue: Issue,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// One Unplanned task in Backlog, as `create_issue` files it.
async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-marker-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let user = db.local_user_id().await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    let issue = engine
        .create_issue(NewIssue {
            workspace_id: Some(workspace),
            title: "Write the parser".into(),
            ..NewIssue::default()
        })
        .await
        .unwrap();
    assert_eq!(issue.status, "backlog");
    World {
        engine,
        workspace,
        user,
        issue,
        directory,
    }
}

impl World {
    fn routine(&self) -> Caller {
        Caller::Lumi {
            user: self.user,
            ask: LumiAsk {
                job: Uuid::now_v7(),
                workspace: self.workspace,
                origin: Origin::Routine,
            },
        }
    }

    /// `run_call` as `handle` makes it, after the tool is found and its
    /// arguments are validated.
    async fn call(&self, caller: &Caller, name: &str, arguments: Value) -> anyhow::Result<Value> {
        let tool = tools::find(Kind::Person, name, false)
            .unwrap_or_else(|| panic!("{name} is a person tool"));
        let args = tools::validate(tool, Some(&arguments)).unwrap();
        let mut touched = Touched::default();
        run_call(&self.engine, caller, name, &args, &mut touched).await
    }

    async fn ready(&self) -> bool {
        sqlx::query_scalar("select ready from issues where id = ?")
            .bind(self.issue.id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn status(&self) -> String {
        sqlx::query_scalar("select status from issues where id = ?")
            .bind(self.issue.id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }
}

/// Done when 6: a routine's Lumi is refused `mark_task` with the asked-only
/// sentence, and the task stays Unplanned.
#[tokio::test]
async fn a_routine_is_refused_mark_task_and_the_task_stays_unplanned() {
    let w = world().await;
    let task = w.issue.id.to_string();
    let error = w
        .call(
            &w.routine(),
            "mark_task",
            json!({"task": task, "as": "ready"}),
        )
        .await
        .expect_err("a routine cannot mark a task");
    let message = format!("{error:#}");
    assert!(!message.contains("there is no tool named"), "{message}");
    assert_eq!(message, ASKED_ONLY);
    assert!(!w.ready().await, "the task stays Unplanned");
}

/// Done when 7: Unplanned does not stop a start; a routine's Lumi moves an
/// Unplanned task to To do.
#[tokio::test]
async fn a_routine_moves_an_unplanned_task_to_to_do() {
    let w = world().await;
    assert!(!w.ready().await, "the task is Unplanned");
    let task = w.issue.id.to_string();
    w.call(
        &w.routine(),
        "move_task",
        json!({"task": task, "status": "todo"}),
    )
    .await
    .unwrap();
    assert_eq!(w.status().await, "todo");
}
