//! Acceptance tests for a Lumi question left on a task (HUL-135): Lumi asks
//! with the person tool `ask_person`, the task points at the question while it
//! is open (`Issue.lumiQuestion`), and a person answers with the app's
//! `answerLumiQuestion` or the person tool `answer_lumi`.
//!
//! What these tests fix (the plan's "Contracts / Interfaces"):
//! - The question is a comment by Lumi; the task's status never changes and
//!   no run starts, whether asking or answering.
//! - One open question per task: a second ask is refused and leaves nothing.
//! - The answer is the person's own comment, stored as written, with
//!   `answers_comment_id` naming the question; the question is then closed.
//! - The asking is a `lumi` row in `mcp_calls`, shown in the task's activity
//!   as "asked a question on this task" for the person Lumi asked for.
//!
//! Lumi's token is obtained the real way: `askLumi`, then the runner's claim.

use async_graphql::Request;
use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::{self, CurrentUser};
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-lumi-questions";
const LUMI_MODEL: &str = "opencode-go/model-x";

/// Every status a person's, so that no move starts a run.
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: human\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

const QUESTION: &str = "Should the export include archived tasks?";

struct Fixture {
    engine: Arc<Engine>,
    http: reqwest::Client,
    base: String,
    dir: PathBuf,
    workspace: Uuid,
    /// "Rosa Park", the workspace's owner and the person who asks Lumi.
    owner: Uuid,
    /// TSK-1 in To do.
    todo: Uuid,
    /// TSK-2, done.
    done: Uuid,
    /// TSK-3, blocked on an agent's question, from To do.
    blocked: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A project with one repository, which a Lumi job needs for its dev shell.
async fn seed_project(db: &Db, workspace: Uuid) -> Uuid {
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let then = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Alpha','TSK',?)")
        .bind(project).bind(workspace).bind(&then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'alpha','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(&then)
        .execute(&db.pool).await.unwrap();
    project
}

async fn seed_task(db: &Db, workspace: Uuid, project: Uuid, key: &str, status: &str) -> Uuid {
    let id = Uuid::now_v7();
    let number: i64 = key.rsplit('-').next().unwrap().parse().unwrap();
    let then = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,null,?,?,?,'The body.',?,?,?)")
        .bind(id).bind(workspace).bind(project).bind(key).bind(number)
        .bind(format!("Task {key}")).bind(status).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    id
}

/// Blocks a task on an agent's question, as `ask_question` leaves it.
async fn block_on_agent_question(db: &Db, task: Uuid) {
    let comment = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, body, pinned, created_at) values (?, ?, 'agent', 'Which database?', 1, ?)")
        .bind(comment).bind(task).bind(Utc::now().to_rfc3339())
        .execute(&db.pool).await.unwrap();
    sqlx::query("update issues set status = 'blocked', status_before_blocked = 'todo', pinned_comment_id = ? where id = ?")
        .bind(comment).bind(task)
        .execute(&db.pool).await.unwrap();
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-lumi-questions-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner: Uuid = sqlx::query_scalar("select user_id from workspace_members limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    sqlx::query("update users set name = 'Rosa Park' where id = ?")
        .bind(owner)
        .execute(&db.pool)
        .await
        .unwrap();
    let project = seed_project(&db, workspace).await;
    let todo = seed_task(&db, workspace, project, "TSK-1", "todo").await;
    let done = seed_task(&db, workspace, project, "TSK-2", "done").await;
    let blocked = seed_task(&db, workspace, project, "TSK-3", "todo").await;
    block_on_agent_question(&db, blocked).await;

    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    engine
        .set_workspace_lumi(workspace, "pi", LUMI_MODEL)
        .await
        .unwrap();
    let state = Arc::new(ApiState {
        engine: engine.clone(),
        token: SERVER_TOKEN.into(),
        runner_id_default: "runner-test".into(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = hulahoop_server::router(state);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Fixture {
        engine,
        http: reqwest::Client::new(),
        base,
        dir,
        workspace,
        owner,
        todo,
        done,
        blocked,
    }
}

impl Fixture {
    /// The app's GraphQL as the owner: the data, or the first error's message.
    async fn gql(&self, query: &str) -> Result<Value, String> {
        let request = Request::new(query).data(CurrentUser { id: self.owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        match response.errors.first() {
            Some(error) => Err(error.message.clone()),
            None => Ok(response.data.into_json().unwrap()),
        }
    }

    async fn post(&self, path: &str, bearer: &str, body: Value) -> (u16, Value) {
        let res = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(bearer)
            .header("accept", "application/json, text/event-stream")
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = res.status().as_u16();
        let text = res.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// The token of a Lumi job the owner asked for, claimed as the runner does.
    async fn lumi(&self) -> String {
        let mutation = format!(
            r#"mutation {{ askLumi(workspaceId: "{}", text: "Look after my tasks.") {{ id }} }}"#,
            self.workspace
        );
        self.gql(&mutation)
            .await
            .unwrap_or_else(|error| panic!("askLumi was refused: {error}"));
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        envelope["spec"]["mcp_token"]
            .as_str()
            .unwrap_or_else(|| panic!("no Lumi job: {envelope}"))
            .to_string()
    }

    /// A personal token of the owner's.
    async fn person(&self) -> String {
        auth::create_api_token(&self.engine.db, self.owner, "mcp")
            .await
            .unwrap()
            .1
    }

    /// `tools/call`'s `result`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        let (status, body) = self.post("/mcp", bearer, body).await;
        assert_eq!(status, 200, "{tool}: {body}");
        assert!(!body["error"].is_object(), "{tool} is not served: {body}");
        body["result"].clone()
    }

    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], false, "{tool} {arguments}: {result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    async fn refused(&self, bearer: &str, tool: &str, arguments: Value) -> String {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], true, "{tool} {arguments}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    async fn ask(&self, lumi: &str, key: &str, question: &str) -> Value {
        self.ok(
            lumi,
            "ask_person",
            json!({"task": key, "question": question}),
        )
        .await
    }

    /// `Issue.lumiQuestion` of `task`, as the app reads it.
    async fn lumi_question(&self, task: Uuid) -> Value {
        let query = format!(
            r#"{{ issue(id: "{task}") {{ lumiQuestion {{ id body authorType createdAt }} }} }}"#
        );
        let data = self
            .gql(&query)
            .await
            .unwrap_or_else(|error| panic!("lumiQuestion: {error}"));
        data["issue"]["lumiQuestion"].clone()
    }

    async fn answer_in_app(&self, task: Uuid, answer: &str) -> Result<Value, String> {
        let mutation = format!(
            r#"mutation {{ answerLumiQuestion(issueId: "{task}", answer: "{answer}") {{ id status lumiQuestion {{ id }} }} }}"#
        );
        self.gql(&mutation).await
    }

    async fn status(&self, task: Uuid) -> String {
        sqlx::query_scalar("select status from issues where id = ?")
            .bind(task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn count(&self, sql: &'static str, task: Uuid) -> i64 {
        sqlx::query_scalar(sql)
            .bind(task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn comments(&self, task: Uuid) -> i64 {
        self.count("select count(*) from comments where issue_id = ?", task)
            .await
    }

    async fn runs(&self, task: Uuid) -> i64 {
        self.count("select count(*) from runs where issue_id = ?", task)
            .await
    }
}

/// The comment answering `question`: author type, author id, body.
async fn answer_row(f: &Fixture, question: &str) -> (String, Option<String>, String) {
    sqlx::query_as("select author_type, author_id, body from comments where answers_comment_id = ?")
        .bind(Uuid::parse_str(question).unwrap())
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap_or_else(|error| panic!("no comment answers {question}: {error}"))
}

// --- Done when 1: the question shows with the task's key -----------------------

#[tokio::test]
async fn a_question_lumi_asks_is_open_on_the_task_and_its_status_stays() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    let asked = f.ask(&lumi, "TSK-1", QUESTION).await;
    assert_eq!(asked["key"], "TSK-1", "{asked}");
    assert!(
        asked["id"].is_string() && asked["created_at"].is_string(),
        "{asked}"
    );

    assert_eq!(
        f.status(f.todo).await,
        "todo",
        "a Lumi question blocks nothing"
    );
    assert_eq!(f.runs(f.todo).await, 0);
    let open = f.lumi_question(f.todo).await;
    assert_eq!(open["body"], QUESTION, "{open}");
    assert_eq!(open["id"], asked["id"]);
    let (author_type, author_id, pinned): (String, Option<String>, bool) =
        sqlx::query_as("select author_type, author_id, pinned from comments where id = ?")
            .bind(Uuid::parse_str(asked["id"].as_str().unwrap()).unwrap())
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(
        (author_type.as_str(), author_id.as_deref(), pinned),
        ("server", Some("lumi"), false)
    );

    // The tools show it too, so Lumi sees its own question waiting.
    let person = f.person().await;
    let task = f.ok(&person, "read_task", json!({"task": "TSK-1"})).await;
    assert_eq!(task["lumi_question"]["question"], QUESTION, "{task}");
    assert_eq!(task["lumi_question"]["id"], asked["id"]);
    assert!(task["lumi_question"]["asked_at"].is_string(), "{task}");
    let other = f.ok(&person, "read_task", json!({"task": "TSK-3"})).await;
    assert!(other["lumi_question"].is_null(), "{other}");

    let listed = f.ok(&person, "list_tasks", json!({})).await;
    let asks = |key: &str| {
        listed["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["key"] == key)
            .unwrap_or_else(|| panic!("{key} is not listed: {listed}"))["lumi_asks"]
            .clone()
    };
    assert_eq!(asks("TSK-1"), true);
    assert_eq!(asks("TSK-3"), false);
}

/// The Inbox's list reads `lumiQuestion` beside each task's key.
#[tokio::test]
async fn the_task_list_carries_the_question_beside_the_key() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-1", QUESTION).await;
    let query = format!(
        r#"{{ issues(workspaceId: "{}") {{ key lumiQuestion {{ body }} }} }}"#,
        f.workspace
    );
    let data = f.gql(&query).await.unwrap_or_else(|e| panic!("{e}"));
    let issues = data["issues"].as_array().unwrap();
    let row = |key: &str| issues.iter().find(|i| i["key"] == key).cloned();
    assert_eq!(
        row("TSK-1").unwrap()["lumiQuestion"]["body"],
        QUESTION,
        "{issues:?}"
    );
    assert!(row("TSK-3").unwrap()["lumiQuestion"].is_null());
}

// --- Done when 2: answering adds a comment and clears the item ----------------

#[tokio::test]
async fn answering_in_the_app_adds_the_persons_comment_and_closes_the_question() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    let question = f.ask(&lumi, "TSK-1", QUESTION).await["id"]
        .as_str()
        .unwrap()
        .to_string();

    let data = f
        .answer_in_app(f.todo, "Yes, all of them.")
        .await
        .unwrap_or_else(|e| panic!("answerLumiQuestion: {e}"));
    let issue = &data["answerLumiQuestion"];
    assert!(issue["lumiQuestion"].is_null(), "{issue}");
    assert_eq!(issue["status"], "todo", "an answer moves nothing");
    assert!(f.lumi_question(f.todo).await.is_null());
    assert_eq!(f.runs(f.todo).await, 0);

    let (author_type, author_id, body) = answer_row(&f, &question).await;
    assert_eq!(author_type, "human");
    assert_eq!(author_id, Some(f.owner.to_string()));
    assert_eq!(body, "Yes, all of them.", "stored as written");

    // Lumi reads the answer the next time it looks, after its question.
    let read = f.ok(&lumi, "read_comments", json!({"task": "TSK-1"})).await;
    let bodies: Vec<&str> = read["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["body"].as_str().unwrap())
        .collect();
    assert_eq!(bodies, [QUESTION, "Yes, all of them."]);
}

#[tokio::test]
async fn answering_with_the_person_tool_does_the_same() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    let question = f.ask(&lumi, "TSK-1", QUESTION).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let person = f.person().await;
    let answered = f
        .ok(
            &person,
            "answer_lumi",
            json!({"task": "tsk-1", "answer": "No, only open ones."}),
        )
        .await;
    assert_eq!(answered["key"], "TSK-1", "{answered}");
    let (author_type, author_id, body) = answer_row(&f, &question).await;
    let answer_id: Uuid =
        sqlx::query_scalar("select id from comments where answers_comment_id = ?")
            .bind(Uuid::parse_str(&question).unwrap())
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(
        answered["comment"],
        answer_id.to_string(),
        "the answer's id"
    );
    assert_eq!(
        (author_type.as_str(), author_id, body.as_str()),
        ("human", Some(f.owner.to_string()), "No, only open ones.")
    );
    assert!(f.lumi_question(f.todo).await.is_null());
    let task = f.ok(&person, "read_task", json!({"task": "TSK-1"})).await;
    assert!(task["lumi_question"].is_null(), "{task}");
    assert_eq!(f.status(f.todo).await, "todo");
}

// --- Done when 3: one open question per task ----------------------------------

#[tokio::test]
async fn a_second_question_on_the_same_task_is_refused_and_leaves_nothing() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-1", QUESTION).await;
    let before = f.comments(f.todo).await;

    let refusal = f
        .refused(
            &lumi,
            "ask_person",
            json!({"task": "TSK-1", "question": "Which format, CSV or JSON?"}),
        )
        .await;
    assert!(
        refusal.starts_with("Lumi already has a question open on TSK-1, asked "),
        "{refusal}"
    );
    assert!(refusal.contains(&format!("\"{QUESTION}\"")), "{refusal}");
    assert!(refusal.contains("It waits in the Inbox"), "{refusal}");
    assert_eq!(
        f.comments(f.todo).await,
        before,
        "a refused ask adds no comment"
    );
    assert_eq!(f.lumi_question(f.todo).await["body"], QUESTION);

    // Another task is free to be asked about.
    f.ask(&lumi, "TSK-3", "Is SQLite enough?").await;

    // Once answered, Lumi may ask again.
    f.answer_in_app(f.todo, "Yes.").await.unwrap();
    f.ask(&lumi, "TSK-1", "Which format, CSV or JSON?").await;
    assert_eq!(
        f.lumi_question(f.todo).await["body"],
        "Which format, CSV or JSON?"
    );
}

// --- Done when 4: recorded as "Lumi, for <person>" -----------------------------

#[tokio::test]
async fn the_asking_is_recorded_as_lumi_for_the_person() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-1", QUESTION).await;

    let (caller, user): (String, Option<Uuid>) = sqlx::query_as(
        "select caller, user_id from mcp_calls where tool = 'ask_person' and issue_id = ?",
    )
    .bind(f.todo)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap_or_else(|error| panic!("no mcp_calls row for ask_person: {error}"));
    assert_eq!((caller.as_str(), user), ("lumi", Some(f.owner)));

    let query = format!(
        r#"{{ issue(id: "{}") {{ lumiActions {{ activity for forMe undo }} }} }}"#,
        f.todo
    );
    let data = f.gql(&query).await.unwrap_or_else(|e| panic!("{e}"));
    let actions = data["issue"]["lumiActions"].as_array().unwrap();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(actions[0]["activity"], "asked a question on this task");
    assert_eq!(actions[0]["for"], "Rosa Park");
    assert_eq!(actions[0]["forMe"], true);
    assert_eq!(actions[0]["undo"], "never");
}

// --- Refusals ------------------------------------------------------------------

#[tokio::test]
async fn only_lumi_asks_and_lumi_does_not_answer() {
    let f = fixture().await;
    let person = f.person().await;
    let refusal = f
        .refused(
            &person,
            "ask_person",
            json!({"task": "TSK-1", "question": QUESTION}),
        )
        .await;
    assert_eq!(
        refusal,
        "only Lumi asks through the Inbox; use comment to write on a task"
    );
    assert!(f.lumi_question(f.todo).await.is_null());

    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-1", QUESTION).await;
    let refusal = f
        .refused(
            &lumi,
            "answer_lumi",
            json!({"task": "TSK-1", "answer": "Yes."}),
        )
        .await;
    assert_eq!(refusal, "Lumi does not answer its own question");
    assert_eq!(f.lumi_question(f.todo).await["body"], QUESTION);
}

#[tokio::test]
async fn a_question_needs_words_and_an_open_task() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    let refused = |key: &'static str, question: String| {
        let lumi = lumi.clone();
        let f = &f;
        async move {
            f.refused(
                &lumi,
                "ask_person",
                json!({"task": key, "question": question}),
            )
            .await
        }
    };
    assert_eq!(
        refused("TSK-1", "   ".into()).await,
        "a question needs words"
    );
    assert_eq!(
        refused("TSK-1", "x".repeat(4097)).await,
        "a question is at most 4096 bytes"
    );
    assert_eq!(
        refused("TSK-2", QUESTION.into()).await,
        "TSK-2 is finished; Lumi asks only about a task that is still open"
    );
    assert_eq!(f.comments(f.todo).await, 0);
    assert_eq!(f.comments(f.done).await, 0);
}

#[tokio::test]
async fn an_answer_needs_words_and_an_open_question() {
    let f = fixture().await;
    let person = f.person().await;
    let refusal = f
        .refused(
            &person,
            "answer_lumi",
            json!({"task": "TSK-1", "answer": "Yes."}),
        )
        .await;
    assert_eq!(refusal, "Lumi has no open question on TSK-1");
    let refusal = f.answer_in_app(f.todo, "Yes.").await.unwrap_err();
    assert!(
        refusal.contains("Lumi has no open question on TSK-1"),
        "{refusal}"
    );

    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-1", QUESTION).await;
    let refusal = f
        .refused(
            &person,
            "answer_lumi",
            json!({"task": "TSK-1", "answer": "  "}),
        )
        .await;
    assert_eq!(refusal, "an answer needs words");
    assert_eq!(
        f.lumi_question(f.todo).await["body"],
        QUESTION,
        "still open"
    );
}

/// A question left on a task that later finishes is no longer offered.
#[tokio::test]
async fn a_finished_tasks_question_is_not_listed() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-1", QUESTION).await;
    sqlx::query("update issues set status = 'cancelled' where id = ?")
        .bind(f.todo)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    assert!(f.lumi_question(f.todo).await.is_null());
}

// --- Beside an agent's question ------------------------------------------------

/// An answer to Lumi does not resume a task blocked on an agent's question.
#[tokio::test]
async fn answering_lumi_on_a_blocked_task_moves_nothing() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-3", QUESTION).await;
    assert_eq!(f.status(f.blocked).await, "blocked");
    f.answer_in_app(f.blocked, "Yes.")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(f.status(f.blocked).await, "blocked");
    assert_eq!(f.runs(f.blocked).await, 0);
}

/// Answering the agent leaves Lumi's question open, and the other way round.
#[tokio::test]
async fn answering_the_agent_leaves_lumis_question_open() {
    let f = fixture().await;
    let lumi = f.lumi().await;
    f.ask(&lumi, "TSK-3", QUESTION).await;
    let person = f.person().await;
    let answered = f
        .ok(
            &person,
            "answer_question",
            json!({"task": "TSK-3", "answer": "Postgres"}),
        )
        .await;
    assert_eq!(answered["status"], "todo", "{answered}");
    assert_eq!(f.lumi_question(f.blocked).await["body"], QUESTION);
}
