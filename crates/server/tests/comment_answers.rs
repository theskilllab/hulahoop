//! Backend acceptance tests for a question and its answer: the answer that
//! resumed a blocked task names the comment it answers, and the task panel's
//! query reads that link on the task's comments.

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

// Criterion: the GraphQL document that feeds the task panel can select the
// link, and the answer points at the question it answers.
#[tokio::test]
async fn the_answer_names_its_question_on_the_tasks_comments() {
    let f = fixture("comment-answers").await;
    let task = create_task(&f, "Choose a cache").await;
    f.engine
        .comment(
            task,
            AuthorType::Agent,
            None,
            "Should the cache expire hourly?",
            true,
        )
        .await
        .unwrap();
    f.engine.move_to(task, IssueStatus::Blocked).await.unwrap();
    f.engine
        .resume_issue(task, "Daily is enough")
        .await
        .unwrap();

    let d = run(
        &f,
        format!(
            r#"{{ issue(id: "{task}") {{ comments(newestFirst: false) {{ id authorType pinned answersCommentId }} }} }}"#
        ),
    )
    .await;
    let comments = d["issue"]["comments"].as_array().unwrap();
    let question = comments
        .iter()
        .find(|c| c["authorType"] == "agent")
        .unwrap_or_else(|| panic!("no question in {d}"));
    let answer = comments
        .iter()
        .find(|c| c["authorType"] == "human")
        .unwrap_or_else(|| panic!("no answer in {d}"));
    assert_eq!(answer["answersCommentId"], question["id"], "{d}");
    assert!(question["answersCommentId"].is_null(), "{d}");
}
