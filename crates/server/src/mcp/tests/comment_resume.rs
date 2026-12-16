//! `comment_and_resume`: the person tool sends a comment and resumes a
//! Blocked task through the engine method the app calls. Lumi's call writes
//! Lumi's comment.

use crate::db::Db;
use crate::engine::{Engine, RunCompletion};
use crate::mcp::lumi_caller::{LumiAsk, Origin};
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use crate::services::{IssueService, RunService};
use chrono::Utc;
use hulahoop_core::{AuthorType, IssueEvent};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

const STEER: &str = "Keep the old column names.";

/// A task in In progress with no repository, and its Developer.
struct Task {
    directory: PathBuf,
    engine: Engine,
    workspace: Uuid,
    issue: Uuid,
    developer: Uuid,
}

impl Drop for Task {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn in_progress() -> Task {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-comment-resume-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (developer, issue) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, created_at, updated_at) values (?,?,null,null,'CMR-2',2,'Columns','in_progress','[\"Developer\"]','[]',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    Task {
        directory,
        engine,
        workspace,
        issue,
        developer,
    }
}

/// A task Blocked because the Developer's run failed.
async fn failed() -> Task {
    let task = in_progress().await;
    let run = task
        .engine
        .start_run(task.issue, Some(task.developer), None)
        .await
        .unwrap();
    let failed: RunCompletion =
        serde_json::from_value(json!({ "status": "failed", "error": "boom" })).unwrap();
    task.engine.complete_run(run.id, failed).await.unwrap();
    task
}

impl Task {
    async fn person(&self) -> Caller {
        Caller::Person {
            user: self.engine.db.local_user_id().await.unwrap(),
        }
    }

    async fn lumi(&self) -> Caller {
        Caller::Lumi {
            user: self.engine.db.local_user_id().await.unwrap(),
            ask: LumiAsk {
                job: Uuid::now_v7(),
                workspace: self.workspace,
                origin: Origin::Routine,
            },
        }
    }

    async fn call(&self, caller: &Caller) -> anyhow::Result<Value> {
        let tool = tools::find(Kind::Person, "comment_and_resume", false)
            .expect("comment_and_resume is a person tool");
        let args = tools::validate(tool, Some(&json!({ "task": "CMR-2", "body": STEER }))).unwrap();
        let mut touched = Touched::default();
        let result = run_call(
            &self.engine,
            caller,
            "comment_and_resume",
            &args,
            &mut touched,
        )
        .await;
        assert!(
            touched.undo.is_none(),
            "comment_and_resume cannot be undone"
        );
        result
    }

    /// The `(author_type, author_id)` of the comment with this body.
    async fn author_of(&self, body: &str) -> Option<(String, Option<String>)> {
        sqlx::query_as(
            "select author_type, author_id from comments where issue_id = ? and body = ?",
        )
        .bind(self.issue)
        .bind(body)
        .fetch_optional(&self.engine.db.pool)
        .await
        .unwrap()
    }

    async fn live_run(&self) -> Option<Uuid> {
        RunService::new(&self.engine.db)
            .live_on(self.issue)
            .await
            .unwrap()
            .map(|run| run.id)
    }

    async fn status(&self) -> String {
        IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap()
            .status
    }
}

#[tokio::test]
async fn a_persons_call_stores_a_human_comment_and_resumes() {
    let task = failed().await;
    let caller = task.person().await;

    let result = task.call(&caller).await.unwrap();

    let run = task.live_run().await.expect("the Developer started again");
    let user = task.engine.db.local_user_id().await.unwrap().to_string();
    assert_eq!(
        task.author_of(STEER).await,
        Some(("human".to_string(), Some(user)))
    );
    assert_eq!(result["key"], json!("CMR-2"));
    assert_eq!(result["resumed"], json!(true));
    assert_eq!(result["status"], json!("in_progress"));
    assert_eq!(result["run"], json!(run.to_string()));
    assert!(result["comment"].is_string(), "{result}");
    assert_eq!(result.get("note"), None);
    assert_eq!(task.status().await, "in_progress");
}

#[tokio::test]
async fn lumis_call_stores_lumis_comment_and_resumes() {
    let task = failed().await;
    let caller = task.lumi().await;

    let result = task.call(&caller).await.unwrap();

    assert_eq!(
        task.author_of(STEER).await,
        Some(("server".to_string(), Some("lumi".to_string())))
    );
    assert_eq!(result["resumed"], json!(true));
    assert_eq!(task.status().await, "in_progress");
    assert!(task.live_run().await.is_some());
}

#[tokio::test]
async fn it_is_refused_on_an_agents_question() {
    let task = in_progress().await;
    let run = Uuid::now_v7();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
        .bind(run).bind(task.issue).bind(task.developer).bind(Utc::now())
        .execute(&task.engine.db.pool).await.unwrap();
    task.engine
        .comment_on_run(
            task.issue,
            AuthorType::Agent,
            None,
            "Which date format?",
            true,
            Some(run),
        )
        .await
        .unwrap();
    task.engine
        .transition(task.issue, IssueEvent::Blocked)
        .await
        .unwrap();
    let caller = task.person().await;

    let refused = task.call(&caller).await.unwrap_err().to_string();

    assert!(
        refused.contains("answer the agent's question instead"),
        "{refused}"
    );
    assert_eq!(task.author_of(STEER).await, None);
    assert_eq!(task.status().await, "blocked");
}
