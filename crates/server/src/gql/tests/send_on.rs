//! `Issue.sendOn` and `sendOnIssue`: the answer box's offer to answer an
//! agent's question without a turn, and the mutation that does it.

use crate::auth::CurrentUser;
use crate::db::Db;
use crate::engine::Engine;
use crate::gql::schema_builder;
use crate::gql::testing::schema_as_owner;
use crate::services::IssueService;
use chrono::Utc;
use hulahoop_core::{AuthorType, IssueEvent};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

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
    let directory = env::temp_dir().join(format!("hulahoop-gql-send-on-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (developer, issue) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, created_at, updated_at) values (?,?,null,null,'SND-1',1,'Sender','in_progress','[\"Developer\"]','[]',?,?)")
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
    /// The task is blocked on a pinned comment by `author`; an agent's comes
    /// from a run of the Developer.
    async fn block_on(&self, author: AuthorType) {
        let run = match author {
            AuthorType::Agent => {
                let run = Uuid::now_v7();
                sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
                    .bind(run).bind(self.issue).bind(self.developer).bind(Utc::now())
                    .execute(&self.engine.db.pool).await.unwrap();
                Some(run)
            }
            _ => None,
        };
        self.engine
            .comment_on_run(self.issue, author, None, "Which date format?", true, run)
            .await
            .unwrap();
        self.engine
            .transition(self.issue, IssueEvent::Blocked)
            .await
            .unwrap();
    }

    async fn offer(&self) -> Value {
        let schema = schema_as_owner(self.engine.clone()).await;
        let query = format!(
            r#"{{ issue(id: "{}") {{ sendOn {{ asker nextAgent status }} }} }}"#,
            self.issue
        );
        let response = schema.execute(query).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()["issue"]["sendOn"].clone()
    }

    fn send_on_mutation(&self) -> String {
        format!(
            r#"mutation {{ sendOnIssue(issueId: "{}", answer: "ISO dates.") {{ id status }} }}"#,
            self.issue
        )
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

/// An agent's question offers the send, saying who asked, who starts (nobody:
/// In review is a person's) and where the task goes.
#[tokio::test]
async fn an_agents_question_offers_the_send() {
    let task = in_progress().await;
    task.block_on(AuthorType::Agent).await;

    assert_eq!(
        task.offer().await,
        json!({ "asker": "Developer", "nextAgent": null, "status": "In review" })
    );
}

/// Nothing is offered on a task that is not blocked, nor on a server note.
#[tokio::test]
async fn no_send_is_offered_without_an_agents_question() {
    let task = in_progress().await;
    assert!(task.offer().await.is_null());

    task.block_on(AuthorType::Server).await;
    assert!(task.offer().await.is_null());
}

/// `sendOnIssue` moves the task where the Developer's finished turn would
/// have, and the Developer does not run.
#[tokio::test]
async fn send_on_issue_moves_the_task_without_the_asker() {
    let task = in_progress().await;
    task.block_on(AuthorType::Agent).await;
    let schema = schema_as_owner(task.engine.clone()).await;

    let response = schema.execute(task.send_on_mutation()).await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    assert_eq!(
        response.data.into_json().unwrap()["sendOnIssue"]["status"],
        json!("in_review")
    );
    assert_eq!(task.status().await, "in_review");
    assert_eq!(task.developer_runs().await, 1);
}

/// A caller who is not a member of the task's workspace is told there is no
/// such task, and nothing moves.
#[tokio::test]
async fn send_on_issue_is_refused_outside_the_workspace() {
    let task = in_progress().await;
    task.block_on(AuthorType::Agent).await;
    let outsider = Uuid::now_v7();
    sqlx::query("insert into users (id, name, email, created_at) values (?, 'Wren', 'wren@example.test', ?)")
        .bind(outsider)
        .bind(Utc::now())
        .execute(&task.engine.db.pool)
        .await
        .unwrap();
    let schema = schema_builder(task.engine.clone())
        .data(CurrentUser { id: outsider })
        .finish();

    let response = schema.execute(task.send_on_mutation()).await;

    let message = response.errors.first().map(|error| error.message.clone());
    assert_eq!(message, Some(format!("no such task: {}", task.issue)));
    assert_eq!(task.status().await, "blocked");
}
