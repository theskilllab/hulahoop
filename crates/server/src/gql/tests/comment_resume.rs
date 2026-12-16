//! `Issue.resumeOffered` and `commentAndResume`: the comment box's offer to
//! send a comment and resume a Blocked task, and the mutation that does it.

use crate::db::Db;
use crate::engine::{Engine, RunCompletion};
use crate::gql::testing::schema_as_owner;
use crate::services::{IssueService, RunService};
use chrono::Utc;
use hulahoop_core::{AuthorType, IssueEvent};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

const STEER: &str = "Keep the old column names.";

/// A task in In progress, the Developer's status, with no repository.
struct Task {
    directory: PathBuf,
    engine: Arc<Engine>,
    issue: Uuid,
    developer: Uuid,
}

impl Drop for Task {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn in_progress() -> Task {
    let directory = env::temp_dir().join(format!("hulahoop-gql-comment-resume-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (developer, issue) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, created_at, updated_at) values (?,?,null,null,'CMR-1',1,'Columns','in_progress','[\"Developer\"]','[]',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Arc::new(Engine::new(db));
    engine.set_workflow(workspace, DOC).await.unwrap();
    Task {
        directory,
        engine,
        issue,
        developer,
    }
}

impl Task {
    /// The Developer's run failed, so the task is Blocked on the server's note.
    async fn fail_a_run(&self) {
        let run = self
            .engine
            .start_run(self.issue, Some(self.developer), None)
            .await
            .unwrap();
        let failed: RunCompletion =
            serde_json::from_value(json!({ "status": "failed", "error": "boom" })).unwrap();
        self.engine.complete_run(run.id, failed).await.unwrap();
    }

    /// The Developer's turn ended in a question.
    async fn ask(&self) {
        let run = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
            .bind(run).bind(self.issue).bind(self.developer).bind(Utc::now())
            .execute(&self.engine.db.pool).await.unwrap();
        self.engine
            .comment_on_run(
                self.issue,
                AuthorType::Agent,
                None,
                "Which date format?",
                true,
                Some(run),
            )
            .await
            .unwrap();
        self.engine
            .transition(self.issue, IssueEvent::Blocked)
            .await
            .unwrap();
    }

    async fn offered(&self) -> Value {
        let schema = schema_as_owner(self.engine.clone()).await;
        let query = format!(r#"{{ issue(id: "{}") {{ resumeOffered }} }}"#, self.issue);
        let response = schema.execute(query).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()["issue"]["resumeOffered"].clone()
    }

    fn mutation(&self) -> String {
        format!(
            r#"mutation {{ commentAndResume(issueId: "{}", body: "{STEER}") {{ comment {{ id body }} resumed note }} }}"#,
            self.issue
        )
    }

    async fn comments(&self) -> i64 {
        sqlx::query_scalar("select count(*) from comments where issue_id = ?")
            .bind(self.issue)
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
async fn resume_is_offered_on_a_failed_run_and_not_on_a_question() {
    let task = in_progress().await;
    assert_eq!(task.offered().await, json!(false));

    task.fail_a_run().await;
    assert_eq!(task.offered().await, json!(true));

    let asked = in_progress().await;
    asked.ask().await;
    assert_eq!(asked.offered().await, json!(false));
}

/// `commentAndResume` stores the comment and starts the agent Resume starts.
#[tokio::test]
async fn comment_and_resume_stores_the_comment_and_resumes() {
    let task = in_progress().await;
    task.fail_a_run().await;
    let schema = schema_as_owner(task.engine.clone()).await;

    let response = schema.execute(task.mutation()).await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let sent = response.data.into_json().unwrap()["commentAndResume"].clone();
    assert_eq!(sent["resumed"], json!(true));
    assert_eq!(sent["note"], Value::Null);
    assert_eq!(sent["comment"]["body"], json!(STEER));
    assert!(sent["comment"]["id"].is_string());
    assert_eq!(task.status().await, "in_progress");
    let live = RunService::new(&task.engine.db)
        .live_on(task.issue)
        .await
        .unwrap()
        .expect("the Developer started again");
    assert_eq!(live.agent_id, task.developer);
}

/// A refusal is a GraphQL error, and no comment is written.
#[tokio::test]
async fn comment_and_resume_on_a_question_is_an_error() {
    let task = in_progress().await;
    task.ask().await;
    let before = task.comments().await;
    let schema = schema_as_owner(task.engine.clone()).await;

    let response = schema.execute(task.mutation()).await;

    let message = response.errors.first().map(|error| error.message.clone());
    assert!(
        message
            .as_deref()
            .is_some_and(|message| message.contains("answer the agent's question instead")),
        "{message:?}"
    );
    assert_eq!(task.comments().await, before);
    assert_eq!(task.status().await, "blocked");
}
