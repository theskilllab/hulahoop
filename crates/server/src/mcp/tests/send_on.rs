//! `answer_question` with `send_on`: the person tool answers without a turn
//! through the engine method the app calls; without the flag it resumes the
//! agent that asked, as it always did.

use crate::db::Db;
use crate::engine::Engine;
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use crate::services::IssueService;
use chrono::Utc;
use hulahoop_core::{AuthorType, IssueEvent};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// A task blocked on the Developer's question in In progress.
struct Asked {
    directory: PathBuf,
    engine: Engine,
    issue: Uuid,
    developer: Uuid,
}

impl Drop for Asked {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn asked() -> Asked {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-send-on-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (developer, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, created_at, updated_at) values (?,?,null,null,'SND-2',2,'Sender','in_progress','[\"Developer\"]','[]',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
        .bind(run).bind(issue).bind(developer).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    engine
        .comment_on_run(
            issue,
            AuthorType::Agent,
            None,
            "Which date format?",
            true,
            Some(run),
        )
        .await
        .unwrap();
    engine.transition(issue, IssueEvent::Blocked).await.unwrap();
    Asked {
        directory,
        engine,
        issue,
        developer,
    }
}

impl Asked {
    async fn answer(&self, arguments: Value) -> Value {
        let tool = tools::find(Kind::Person, "answer_question", false)
            .expect("answer_question is a person tool");
        let args = tools::validate(tool, Some(&arguments)).unwrap();
        let caller = Caller::Person {
            user: self.engine.db.local_user_id().await.unwrap(),
        };
        run_call(
            &self.engine,
            &caller,
            "answer_question",
            &args,
            &mut Touched::default(),
        )
        .await
        .unwrap()
    }

    async fn developer_runs(&self) -> i64 {
        sqlx::query_scalar("select count(*) from runs where agent_id = ?")
            .bind(self.developer)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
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
async fn answer_question_with_send_on_answers_without_a_turn() {
    let task = asked().await;

    let result = task
        .answer(json!({ "task": "SND-2", "answer": "ISO dates.", "send_on": true }))
        .await;

    assert_eq!(
        result,
        json!({ "key": "SND-2", "status": "in_review", "sent_on": true })
    );
    assert_eq!(task.status().await, "in_review");
    assert_eq!(task.developer_runs().await, 1);
}

#[tokio::test]
async fn answer_question_without_send_on_resumes_the_asker() {
    let task = asked().await;

    let result = task
        .answer(json!({ "task": "SND-2", "answer": "ISO dates." }))
        .await;

    assert_eq!(result["status"], json!("in_progress"));
    assert_eq!(result.get("sent_on"), None);
    assert_eq!(task.status().await, "in_progress");
    assert_eq!(task.developer_runs().await, 2);
}
