//! Acceptance tests for Lumi through the person tools: a Lumi question's job
//! is handed a token `hlt_…` that is the asking person, marked as Lumi,
//! offered every person tool; what it changes is read back from the record as
//! `LumiMessage.actions` and `Issue.lumiActions`.
//!
//! What these tests fix (see the task's plan, "Contracts / Interfaces"):
//! - The token is `hlt_<job id, simple hex>_<hex HMAC-SHA256(mcp_run_token_key,
//!   "lumi:" ++ job id bytes)>`, handed out in the claimed job's spec as
//!   `mcp_token`, and alive only while the `lumi` job is `running`.
//! - It lists exactly a person's tools; a run tool is a JSON-RPC `-32602`.
//!   It opens nothing but `/mcp`.
//! - It reads only where the asker is a member, and a call without
//!   `workspace` lands in the question's workspace.
//! - Every call is an `mcp_calls` row with `caller = 'lumi'`, the asker and
//!   `lumi_job_id`; GraphQL's `LumiMessage.reading` and `sources` are read
//!   from those rows.
//! - `askLumi` refuses a non-member; the question's snapshot is small.
//!
//! The token is obtained the real way: `askLumi`, then the runner's claim.

use async_graphql::Request;
use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::{self, CurrentUser};
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use ring::hmac::{self, Key};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-lumi-tools";
const LUMI_MODEL: &str = "opencode-go/model-x";

/// A workflow with one line no snapshot may carry.
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: human\n\nNext: In review - once the release notes are written\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";
const WORKFLOW_LINE: &str = "once the release notes are written";

/// The person tools that only read, sorted.
const READING_TOOLS: [&str; 15] = [
    "list_agents",
    "list_milestones",
    "list_notes",
    "list_projects",
    "list_proposals",
    "list_runs",
    "list_tasks",
    "read_checklist",
    "read_comments",
    "read_costs",
    "read_effort",
    "read_run",
    "read_split",
    "read_task",
    "updates",
];

/// Person tools that change something, which part 1 did not offer Lumi.
const CHANGING_TOOLS: [&str; 6] = [
    "comment",
    "create_sub_task",
    "create_task",
    "move_task",
    "retry_run",
    "cancel_run",
];

/// The primary workspace ("Local", the asker its owner), a second workspace
/// the asker also belongs to, and a third the asker does not.
struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    /// TSK-1, with the Developer's finished run, and TSK-2.
    tasks: [Uuid; 2],
    /// The run on TSK-1.
    run: Uuid,
    /// "Second": newer than "Local", the asker a member, SEC-1 in it.
    second: Uuid,
    /// "Elsewhere": the asker is not a member; ELS-1 in it.
    foreign_task: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn seed_workspace(db: &Db, name: &str, slug: &str, prefix: &str) -> Uuid {
    let id = Uuid::now_v7();
    // Newer than the seeded one: the oldest workspace is the primary one, which
    // a tool left without `workspace` reads.
    let created = (Utc::now() + Duration::minutes(1)).to_rfc3339();
    sqlx::query(
        "insert into workspaces (id, name, slug, default_prefix, created_at) values (?,?,?,?,?)",
    )
    .bind(id)
    .bind(name)
    .bind(slug)
    .bind(prefix)
    .bind(created)
    .execute(&db.pool)
    .await
    .unwrap();
    id
}

/// A project with one repository, which a Lumi job needs for its dev shell.
async fn seed_project(db: &Db, workspace: Uuid, name: &str, prefix: &str) -> Uuid {
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let then = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    sqlx::query(
        "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,?,?, ?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(name)
    .bind(prefix)
    .bind(&then)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,?,'/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(name.to_lowercase()).bind(&then)
        .execute(&db.pool).await.unwrap();
    project
}

async fn seed_task(
    db: &Db,
    workspace: Uuid,
    project: Option<Uuid>,
    key: &str,
    status: &str,
) -> Uuid {
    let id = Uuid::now_v7();
    let number: i64 = key.rsplit('-').next().unwrap().parse().unwrap();
    let then = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,null,?,?,?,'The body.',?,?,?)")
        .bind(id).bind(workspace).bind(project).bind(key).bind(number)
        .bind(format!("Task {key}")).bind(status).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    id
}

async fn seed_run(db: &Db, workspace: Uuid, task: Uuid, dir: &Path) -> Uuid {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    let then = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi',?,?,?)")
        .bind(agent).bind(workspace).bind(LUMI_MODEL).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, error, failure_category, created_at, finished_at) values (?,?,null,?,1,'main','prompt',?,'failed','model-x','The key was refused.','auth',?,?)")
        .bind(run).bind(task).bind(agent).bind(dir.join("runs/dev").to_string_lossy().to_string())
        .bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    run
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-mcp-lumi-{}", Uuid::now_v7()));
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
    let project = seed_project(&db, workspace, "Alpha", "TSK").await;
    let tasks = [
        seed_task(&db, workspace, Some(project), "TSK-1", "in_progress").await,
        seed_task(&db, workspace, Some(project), "TSK-2", "backlog").await,
    ];
    let run = seed_run(&db, workspace, tasks[0], &dir).await;

    let second = seed_workspace(&db, "Second", "second", "SEC").await;
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(second)
    .bind(owner)
    .execute(&db.pool)
    .await
    .unwrap();
    let second_project = seed_project(&db, second, "Gamma", "SEC").await;
    seed_task(&db, second, Some(second_project), "SEC-1", "todo").await;

    let foreign = seed_workspace(&db, "Elsewhere", "elsewhere", "ELS").await;
    let foreign_task = seed_task(&db, foreign, None, "ELS-1", "in_progress").await;

    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    for lumi in [workspace, second] {
        engine
            .set_workspace_lumi(lumi, "pi", LUMI_MODEL)
            .await
            .unwrap();
    }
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
        base,
        engine,
        http: reqwest::Client::new(),
        dir,
        workspace,
        owner,
        tasks,
        run,
        second,
        foreign_task,
    }
}

/// A claimed Lumi job: its id and the token its spec carries.
struct Job {
    id: Uuid,
    token: String,
}

impl Fixture {
    /// The app's GraphQL as `user`: the data, or the first error's message.
    async fn gql_as(&self, user: Uuid, query: &str) -> Result<Value, String> {
        let request = Request::new(query).data(CurrentUser { id: user });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        match response.errors.first() {
            Some(error) => Err(error.message.clone()),
            None => Ok(response.data.into_json().unwrap()),
        }
    }

    async fn ask(&self, workspace: Uuid, text: &str) {
        let mutation = format!(
            r#"mutation {{ askLumi(workspaceId: "{workspace}", text: "{text}") {{ id }} }}"#
        );
        self.gql_as(self.owner, &mutation)
            .await
            .unwrap_or_else(|error| panic!("askLumi was refused: {error}"));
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

    /// The runner's claim of the next Lumi job.
    async fn claim(&self) -> Job {
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        assert!(
            envelope.is_object(),
            "no Lumi job was handed out: {envelope}"
        );
        let id = Uuid::parse_str(envelope["job"]["id"].as_str().unwrap()).unwrap();
        let token = envelope["spec"]["mcp_token"]
            .as_str()
            .unwrap_or_else(|| panic!("a Lumi job's spec carries no mcp_token: {envelope}"))
            .to_string();
        Job { id, token }
    }

    /// Ask in `workspace` and claim the job, as the runner does.
    async fn asked(&self, workspace: Uuid) -> Job {
        self.ask(workspace, "What happened lately?").await;
        self.claim().await
    }

    async fn complete(&self, job: Uuid) {
        let (status, body) = self
            .post(
                &format!("/internal/jobs/{job}/complete"),
                SERVER_TOKEN,
                json!({"result": {"reply": "The run failed on its key."}}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
    }

    /// One JSON-RPC request to `/mcp`: the HTTP status and the body.
    async fn rpc(&self, bearer: &str, method: &str, params: Value) -> (u16, Value) {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.post("/mcp", bearer, body).await
    }

    /// `tools/call`'s `result`, or `{"rpc_error": ..}`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let (status, body) = self
            .rpc(
                bearer,
                "tools/call",
                json!({"name": tool, "arguments": arguments}),
            )
            .await;
        assert_eq!(status, 200, "{tool}: {body}");
        if body["error"].is_object() {
            return json!({"rpc_error": body["error"]});
        }
        body["result"].clone()
    }

    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], false, "{tool} {arguments}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    /// The meta key run tokens are signed with.
    async fn token_key(&self) -> hmac::Key {
        let stored: String =
            sqlx::query_scalar("select value from meta where key = 'mcp_run_token_key'")
                .fetch_one(&self.engine.db.pool)
                .await
                .unwrap();
        Key::new(hmac::HMAC_SHA256, &hex::decode(stored).unwrap())
    }

    async fn signed(&self, bytes: &[u8]) -> String {
        hex::encode(hmac::sign(&self.token_key().await, bytes).as_ref())
    }

    async fn messages(&self, workspace: Uuid) -> Vec<Value> {
        let query = format!(
            r#"{{ lumiMessages(workspaceId: "{workspace}") {{ role askedBy reading {{ issueId key title }} sources {{ issueId key title }} }} }}"#
        );
        let data = self
            .gql_as(self.owner, &query)
            .await
            .unwrap_or_else(|error| panic!("lumiMessages: {error}"));
        data["lumiMessages"].as_array().unwrap().clone()
    }

    /// The question row (`user`) and, once answered, the reply (`lumi`).
    async fn question_and_reply(&self, workspace: Uuid) -> (Value, Option<Value>) {
        let messages = self.messages(workspace).await;
        let question = messages
            .iter()
            .rev()
            .find(|m| m["role"] == "user")
            .cloned()
            .unwrap_or_else(|| panic!("no question: {messages:?}"));
        let reply = messages.iter().rev().find(|m| m["role"] == "lumi").cloned();
        (question, reply)
    }

    fn source(&self, task: Uuid, key: &str) -> Value {
        json!({"issueId": task.to_string(), "key": key, "title": format!("Task {key}")})
    }

    async fn count(&self, sql: &'static str, id: Uuid) -> i64 {
        sqlx::query_scalar(sql)
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }
}

fn tool_names(body: &Value) -> Vec<String> {
    body["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools: {body}"))
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

// --- The token and what it offers --------------------------------------------

#[tokio::test]
async fn a_lumi_token_lists_exactly_a_persons_tools() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let (status, body) = f.rpc(&job.token, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{body}");
    let mut listed = tool_names(&body);
    listed.sort();
    let person = auth::create_api_token(&f.engine.db, f.owner, "mcp")
        .await
        .unwrap()
        .1;
    let (_, body) = f.rpc(&person, "tools/list", json!({})).await;
    let mut persons = tool_names(&body);
    persons.sort();
    assert_eq!(listed, persons, "Lumi is offered every person tool");
    for tool in READING_TOOLS.iter().chain(CHANGING_TOOLS.iter()) {
        assert!(listed.iter().any(|name| name == tool), "{tool} is missing");
    }
    assert!(!listed.iter().any(|name| name == "record_verdict"));

    // A run's tool is not this token's.
    let result = f
        .call(&job.token, "record_verdict", json!({"verdict": "done"}))
        .await;
    assert_eq!(result["rpc_error"]["code"], -32602, "{result}");
}

#[tokio::test]
async fn a_lumi_token_lives_only_while_its_job_runs() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let lumi_bytes = [b"lumi:".as_slice(), job.id.as_bytes()].concat();
    let expected = format!("hlt_{}_{}", job.id.simple(), f.signed(&lumi_bytes).await);
    assert_eq!(job.token, expected, "the token is derived, not stored");
    assert_eq!(f.rpc(&job.token, "ping", json!({})).await.0, 200);

    // Not yet claimed: the same token is refused.
    let set_status = |status: &'static str| {
        sqlx::query("update runner_jobs set status = ? where id = ?")
            .bind(status)
            .bind(job.id)
            .execute(&f.engine.db.pool)
    };
    set_status("queued").await.unwrap();
    assert_eq!(f.rpc(&job.token, "ping", json!({})).await.0, 401);
    set_status("running").await.unwrap();
    assert_eq!(f.rpc(&job.token, "ping", json!({})).await.0, 200);

    // A tampered signature, and a run token's signature for the same uuid.
    let mut tampered = job.token.clone();
    let last = tampered.pop().unwrap();
    tampered.push(if last == '0' { '1' } else { '0' });
    assert_eq!(f.rpc(&tampered, "ping", json!({})).await.0, 401);
    let run_signature = f.signed(job.id.as_bytes()).await;
    let borrowed = format!("hlt_{}_{run_signature}", job.id.simple());
    assert_eq!(f.rpc(&borrowed, "ping", json!({})).await.0, 401);

    // It opens nothing but `/mcp`.
    let (graphql, _) = f
        .post("/graphql", &job.token, json!({"query": "{ me { id } }"}))
        .await;
    assert_eq!(graphql, 401);
    let (internal, _) = f
        .post("/internal/jobs/claim", &job.token, json!({"lumi": true}))
        .await;
    assert_eq!(internal, 401);

    f.complete(job.id).await;
    assert_eq!(f.rpc(&job.token, "ping", json!({})).await.0, 401);
}

// --- Where Lumi may read ------------------------------------------------------

#[tokio::test]
async fn lumi_cannot_read_a_workspace_the_asker_is_not_a_member_of() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let result = f
        .call(
            &job.token,
            "read_task",
            json!({"task": f.foreign_task.to_string()}),
        )
        .await;
    assert_eq!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("no such task"), "{text}");
    assert!(!text.contains("ELS-1"), "{text}");

    // Its own workspace is open to it until the asker is taken out of it.
    f.ok(&job.token, "list_tasks", json!({})).await;
    sqlx::query("delete from workspace_members where workspace_id = ? and user_id = ?")
        .bind(f.workspace)
        .bind(f.owner)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let (status, body) = f
        .rpc(
            &job.token,
            "tools/call",
            json!({"name": "list_tasks", "arguments": {}}),
        )
        .await;
    let refused = status == 401 || body["result"]["isError"] == true || body["error"].is_object();
    assert!(refused, "a removed member still reads: {status} {body}");
}

#[tokio::test]
async fn a_call_without_workspace_lands_in_the_questions_workspace() {
    let f = fixture().await;
    let job = f.asked(f.second).await;
    let listed = f.ok(&job.token, "list_tasks", json!({})).await;
    let keys: Vec<&str> = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["SEC-1"], "{listed}");

    let (arguments, workspace): (String, Option<Uuid>) =
        sqlx::query_as("select arguments, workspace_id from mcp_calls where tool = 'list_tasks'")
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    let arguments: Value = serde_json::from_str(&arguments).unwrap();
    assert_eq!(
        arguments["workspace"],
        f.second.to_string(),
        "the record shows the workspace that was used"
    );
    assert_eq!(workspace, Some(f.second));
}

// --- The record, `reading` and `sources` ---------------------------------------

/// Done when 1: a scripted session reads a task that was not written out;
/// the rows are left and the reply's `sources` names the task.
#[tokio::test]
async fn reading_a_run_leaves_lumi_rows_and_names_the_task_as_a_source() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let runs = f
        .ok(&job.token, "list_runs", json!({"task": "TSK-1"}))
        .await;
    assert_eq!(runs["runs"][0]["id"], f.run.to_string(), "{runs}");
    f.ok(&job.token, "read_run", json!({"run": f.run.to_string()}))
        .await;

    type Row = (
        String,
        String,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "select caller, tool, user_id, run_id, issue_id, lumi_job_id from mcp_calls order by created_at, rowid",
    )
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    let lumi = |tool: &str| {
        (
            "lumi".to_string(),
            tool.to_string(),
            Some(f.owner),
            None,
            Some(f.tasks[0]),
            Some(job.id),
        )
    };
    assert_eq!(rows, vec![lumi("list_runs"), lumi("read_run")]);

    let (question, reply) = f.question_and_reply(f.workspace).await;
    assert_eq!(question["askedBy"], f.owner.to_string());
    assert_eq!(question["reading"], f.source(f.tasks[0], "TSK-1"));
    assert!(reply.is_none(), "answered before the job completed");

    f.complete(job.id).await;
    let (question, reply) = f.question_and_reply(f.workspace).await;
    assert!(question["reading"].is_null(), "{question}");
    let reply = reply.expect("a reply once the job completed");
    assert_eq!(reply["sources"], json!([f.source(f.tasks[0], "TSK-1")]));
}

/// `reading` is the newest call that names a task; `sources` are distinct,
/// first read first, and only of calls that succeeded.
#[tokio::test]
async fn reading_keeps_the_last_task_and_sources_are_distinct_first_read_first() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let token = &job.token;
    f.ok(token, "read_task", json!({"task": "TSK-2"})).await;
    f.ok(token, "read_run", json!({"run": f.run.to_string()}))
        .await;
    f.ok(token, "read_task", json!({"task": "TSK-2"})).await;
    let foreign = f
        .call(
            token,
            "read_task",
            json!({"task": f.foreign_task.to_string()}),
        )
        .await;
    assert_eq!(foreign["isError"], true, "{foreign}");
    f.ok(token, "list_notes", json!({})).await;

    let (question, _) = f.question_and_reply(f.workspace).await;
    assert_eq!(
        question["reading"],
        f.source(f.tasks[1], "TSK-2"),
        "a call naming no task leaves the last task showing"
    );
    f.complete(job.id).await;
    let (_, reply) = f.question_and_reply(f.workspace).await;
    assert_eq!(
        reply.unwrap()["sources"],
        json!([f.source(f.tasks[1], "TSK-2"), f.source(f.tasks[0], "TSK-1")])
    );
}

// --- Asking -------------------------------------------------------------------

#[tokio::test]
async fn ask_lumi_by_a_non_member_is_refused() {
    let f = fixture().await;
    let stranger = Uuid::now_v7();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Amy', 'amy@example.test', ?)",
    )
    .bind(stranger)
    .bind(Utc::now().to_rfc3339())
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    let mutation = format!(
        r#"mutation {{ askLumi(workspaceId: "{}", text: "What is going on?") {{ id }} }}"#,
        f.workspace
    );
    let error = f.gql_as(stranger, &mutation).await.unwrap_err();
    assert!(
        error.contains("you are not a member of this workspace"),
        "{error}"
    );
    let stored = f
        .count(
            "select count(*) from lumi_messages where workspace_id = ?",
            f.workspace,
        )
        .await;
    assert_eq!(stored, 0);
    let queued: i64 = sqlx::query_scalar("select count(*) from runner_jobs where kind = 'lumi'")
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(queued, 0);
}

/// The snapshot in the prompt: workspace, asker, date, projects and counts;
/// no task list and no workflow text. The question row and the payload name
/// the asker.
#[tokio::test]
async fn the_snapshot_is_small_and_the_question_names_its_asker() {
    let f = fixture().await;
    f.ask(f.workspace, "What happened lately?").await;
    let (job, payload): (Uuid, String) =
        sqlx::query_as("select id, payload from runner_jobs where kind = 'lumi'")
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    let payload: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(payload["asked_by"], f.owner.to_string(), "{payload}");

    let prompt = payload["system_prompt"].as_str().unwrap();
    assert!(!prompt.contains("Task TSK-2"), "a task list in the prompt");
    assert!(
        !prompt.contains(WORKFLOW_LINE),
        "the workflow in the prompt"
    );
    let snapshot = prompt
        .split_once("## Workspace snapshot")
        .and_then(|(_, rest)| rest.split_once("```json\n"))
        .and_then(|(_, rest)| rest.split_once("\n```"))
        .map(|(json, _)| serde_json::from_str::<Value>(json).unwrap())
        .unwrap_or_else(|| panic!("no snapshot block: {prompt}"));
    assert_eq!(snapshot["workspace"]["id"], f.workspace.to_string());
    assert_eq!(snapshot["workspace"]["name"], "Local");
    assert_eq!(snapshot["asked_by"], "Rosa Park");
    assert_eq!(
        snapshot["today"],
        Utc::now().date_naive().to_string(),
        "{snapshot}"
    );
    assert_eq!(
        snapshot["counts"],
        json!({"backlog": 1, "todo": 0, "in_progress": 1, "in_review": 0, "blocked": 0})
    );
    let projects = snapshot["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1, "{snapshot}");
    assert_eq!(projects[0]["name"], "Alpha");
    assert_eq!(projects[0]["prefix"], "TSK");
    assert_eq!(projects[0]["open"], 2);
    for absent in [
        "issues",
        "tasks",
        "workflow",
        "memories",
        "agents",
        "milestones",
    ] {
        assert!(snapshot.get(absent).is_none(), "{absent} in {snapshot}");
    }

    let (asked_by, answer_job): (Option<Uuid>, Option<Uuid>) =
        sqlx::query_as("select asked_by, answer_job_id from lumi_messages where role = 'user'")
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(asked_by, Some(f.owner));
    assert_eq!(answer_job, Some(job));
}

// --- Acting ------------------------------------------------------------------

/// What every action row is asked for.
const ACTION_FIELDS: &str =
    "id state text activity reason group task { issueId key title } undo for forMe createdAt";

/// The five changes of Done when 1, made through `/mcp` with `token`: TSK-2
/// moved to todo, TSK-1's failed run started again, a comment on TSK-1 that
/// mentions Lumi, a new task and a sub-task of TSK-2. The new tasks' keys.
async fn act(f: &Fixture, token: &str) -> (String, String) {
    let moved = f
        .ok(
            token,
            "move_task",
            json!({"task": "TSK-2", "status": "todo"}),
        )
        .await;
    assert_eq!(moved["status"], "todo", "{moved}");
    f.ok(token, "retry_run", json!({"task": "TSK-1"})).await;
    f.ok(
        token,
        "comment",
        json!({"task": "TSK-1", "body": "@Lumi what is next here?"}),
    )
    .await;
    let created = f
        .ok(token, "create_task", json!({"title": "Write the parser"}))
        .await;
    let sub = f
        .ok(
            token,
            "create_sub_task",
            json!({"task": "TSK-2", "title": "Read the format"}),
        )
        .await;
    let key = |made: &Value| made["key"].as_str().unwrap().to_string();
    (key(&created), key(&sub))
}

impl Fixture {
    /// Complete `job` with Lumi's answer object as the runner passes it.
    async fn complete_with(&self, job: Uuid, result: Value) {
        let (status, body) = self
            .post(
                &format!("/internal/jobs/{job}/complete"),
                SERVER_TOKEN,
                json!({ "result": result }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
    }

    /// The newest reply's `actions`, `chips` and `skipped`, as `user` sees it.
    async fn reply_lists(&self, user: Uuid) -> Value {
        let query = format!(
            r#"{{ lumiMessages(workspaceId: "{}") {{ role actions {{ {ACTION_FIELDS} }} chips skipped {{ task {{ issueId key title }} reason }} }} }}"#,
            self.workspace
        );
        let data = self
            .gql_as(user, &query)
            .await
            .unwrap_or_else(|error| panic!("lumiMessages: {error}"));
        let messages = data["lumiMessages"].as_array().unwrap();
        let question = messages.iter().rev().find(|m| m["role"] == "user").unwrap();
        assert_eq!(
            question["actions"],
            json!([]),
            "a question row has no actions"
        );
        assert_eq!(question["chips"], json!([]));
        assert_eq!(question["skipped"], json!([]));
        messages
            .iter()
            .rev()
            .find(|m| m["role"] == "lumi")
            .cloned()
            .unwrap_or_else(|| panic!("no reply: {messages:?}"))
    }

    async fn task_status(&self, task: Uuid) -> String {
        sqlx::query_scalar("select status from issues where id = ?")
            .bind(task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn task_id(&self, key: &str) -> Uuid {
        sqlx::query_scalar("select id from issues where issue_key = ?")
            .bind(key)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// The text of a tool's error, after asserting it is one.
    async fn refused(&self, bearer: &str, tool: &str, arguments: Value) -> String {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], true, "{tool} {arguments}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }
}

/// Done when 1 and 3: asked to move, start, comment on and create, Lumi's
/// job does it through the person tools with no Apply step, every change is
/// a `lumi` row for the person, and the reply lists each action.
#[tokio::test]
async fn lumi_acts_through_the_person_tools_and_the_reply_lists_each_action() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let (created, sub) = act(&f, &job.token).await;

    // Done at once: no proposal, nothing to apply. (TSK-2's own status now
    // follows its new sub-task, so the move is checked by its answer in `act`.)
    let live: i64 = f
        .count(
            "select count(*) from runs where issue_id = ? and status in ('queued', 'running')",
            f.tasks[0],
        )
        .await;
    assert_eq!(live, 1, "retry_run started a run");
    f.task_id(&created).await;
    let read = f.ok(&job.token, "read_task", json!({"task": sub})).await;
    assert!(
        read.to_string().contains("TSK-2"),
        "{sub} is a sub-task of TSK-2: {read}"
    );

    // The comment is Lumi's, and `@Lumi` in it asks nothing.
    let (author_type, author_id): (String, String) = sqlx::query_as(
        "select author_type, author_id from comments where issue_id = ? and body like '%what is next here%'",
    )
    .bind(f.tasks[0])
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(
        (author_type.as_str(), author_id.as_str()),
        ("server", "lumi")
    );
    let lumi_jobs: i64 = sqlx::query_scalar("select count(*) from runner_jobs where kind = 'lumi'")
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(lumi_jobs, 1, "Lumi's own @Lumi queues no question");

    assert_each_change_is_a_lumi_row(&f, job.id).await;

    f.complete_with(
        job.id,
        json!({
            "reply": "Done: TSK-2 is in todo and TSK-1 runs again.",
            "chips": ["Start TSK-2", "Plan the parser"],
            "skipped": [
                {"task": "TSK-1", "reason": "Its run is already going."},
                {"task": "NOPE-9", "reason": "There is no such task."}
            ],
            "format": "object"
        }),
    )
    .await;

    let reply = f.reply_lists(f.owner).await;
    assert_reply_lists_each_action(&f, &reply, &created).await;

    // Done when 2: what Lumi skipped is stored with its reason (P7).
    assert_eq!(reply["chips"], json!(["Start TSK-2", "Plan the parser"]));
    assert_eq!(
        reply["skipped"],
        json!([
            {"task": f.source(f.tasks[0], "TSK-1"), "reason": "Its run is already going."},
            {"task": null, "reason": "NOPE-9: There is no such task."}
        ])
    );
}

/// Every change is a `lumi` row with the asker and the job.
async fn assert_each_change_is_a_lumi_row(f: &Fixture, job: Uuid) {
    type Row = (String, String, Option<Uuid>, Option<Uuid>, bool);
    let rows: Vec<Row> = sqlx::query_as(
        "select caller, tool, user_id, lumi_job_id, ok from mcp_calls where tool != 'read_task' order by created_at, rowid",
    )
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    let tools: Vec<&str> = rows.iter().map(|row| row.1.as_str()).collect();
    assert_eq!(
        tools,
        [
            "move_task",
            "retry_run",
            "comment",
            "create_task",
            "create_sub_task"
        ]
    );
    for (caller, tool, user, lumi_job, ok) in &rows {
        assert_eq!(caller, "lumi", "{tool}");
        assert_eq!(*user, Some(f.owner), "{tool}");
        assert_eq!(*lumi_job, Some(job), "{tool}");
        assert!(ok, "{tool}");
    }
}

/// The reply lists the five changes of `act`, in order, each done for Rosa.
async fn assert_reply_lists_each_action(f: &Fixture, reply: &Value, created: &str) {
    let actions = reply["actions"].as_array().unwrap();
    let texts: Vec<&str> = actions
        .iter()
        .map(|a| a["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        texts,
        [
            "Moved TSK-2 to todo".to_string(),
            "Started TSK-1".into(),
            "Commented on TSK-1".into(),
            format!("Created {created}"),
            "Created a sub-task of TSK-2".into(),
        ]
    );
    let activities: Vec<&str> = actions
        .iter()
        .map(|a| a["activity"].as_str().unwrap())
        .collect();
    assert_eq!(
        activities,
        [
            "moved this task to todo",
            "started this task",
            "commented on this task",
            "created this task",
            "created a sub-task of this task"
        ]
    );
    for action in actions {
        assert_eq!(action["state"], "done", "{action}");
        assert_eq!(action["for"], "Rosa Park", "{action}");
        assert_eq!(action["forMe"], true, "{action}");
        assert!(action["reason"].is_null(), "{action}");
        assert!(action["createdAt"].is_string(), "{action}");
    }
    assert_eq!(actions[0]["task"], f.source(f.tasks[1], "TSK-2"));
    assert_eq!(actions[0]["undo"], "none");
    assert_eq!(actions[1]["undo"], "never", "retry_run can never be undone");
    assert!(actions[3]["group"].is_null());
    assert_eq!(actions[4]["group"], "New sub-tasks");
    assert_eq!(actions[4]["task"], f.source(f.tasks[1], "TSK-2"));
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "select id from mcp_calls where tool != 'read_task' order by created_at, rowid",
    )
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    let listed: Vec<String> = actions
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_string())
        .collect();
    let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    assert_eq!(listed, ids, "an action is its mcp_calls row");
}

/// Seen by another member of the workspace, the actions are for Rosa, not
/// for them.
#[tokio::test]
async fn for_me_is_false_for_another_member() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    f.ok(
        &job.token,
        "move_task",
        json!({"task": "TSK-2", "status": "todo"}),
    )
    .await;
    f.complete(job.id).await;
    let other = Uuid::now_v7();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Amy', 'amy@example.test', ?)",
    )
    .bind(other)
    .bind(Utc::now().to_rfc3339())
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(f.workspace)
    .bind(other)
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    let reply = f.reply_lists(other).await;
    let action = &reply["actions"][0];
    assert_eq!(action["text"], "Moved TSK-2 to todo", "{reply}");
    assert_eq!(action["for"], "Rosa Park");
    assert_eq!(action["forMe"], false);
    assert_eq!(
        reply["chips"],
        json!([]),
        "an answer with no lists has none"
    );
    assert_eq!(reply["skipped"], json!([]));
}

/// Done when 2: a refused action is listed with its reason. A reading call is
/// not an action; `cancel_run` can never be undone.
#[tokio::test]
async fn a_refused_action_is_listed_with_its_reason() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let token = &job.token;

    // The workflow does not declare Backlog → In review.
    let undeclared = f
        .refused(
            token,
            "move_task",
            json!({"task": "TSK-2", "status": "in_review"}),
        )
        .await;
    assert_eq!(f.task_status(f.tasks[1]).await, "backlog");

    // A sub-task is not broken down further.
    let sub = f
        .ok(
            token,
            "create_sub_task",
            json!({"task": "TSK-2", "title": "Read the format"}),
        )
        .await;
    let sub = sub["key"].as_str().unwrap().to_string();
    let nested = f
        .refused(
            token,
            "create_sub_task",
            json!({"task": sub, "title": "Too deep"}),
        )
        .await;

    f.ok(token, "read_task", json!({"task": "TSK-1"})).await;
    f.ok(token, "retry_run", json!({"task": "TSK-1"})).await;
    f.ok(token, "cancel_run", json!({"task": "TSK-1"})).await;
    f.complete(job.id).await;

    let reply = f.reply_lists(f.owner).await;
    let actions = reply["actions"].as_array().unwrap();
    let rows: Vec<(&str, &str, &str)> = actions
        .iter()
        .map(|a| {
            (
                a["state"].as_str().unwrap(),
                a["text"].as_str().unwrap(),
                a["undo"].as_str().unwrap(),
            )
        })
        .collect();
    let created_sub = "Created a sub-task of TSK-2".to_string();
    let nested_text = format!("Created a sub-task of {sub}");
    assert_eq!(
        rows,
        [
            ("refused", "Moved TSK-2 to in_review", "none"),
            ("done", created_sub.as_str(), "none"),
            ("refused", nested_text.as_str(), "none"),
            ("done", "Started TSK-1", "never"),
            ("done", "Cancelled the run on TSK-1", "never"),
        ],
        "a reading call is not an action"
    );
    assert_eq!(actions[0]["reason"], undeclared.as_str());
    assert_eq!(actions[2]["reason"], nested.as_str());
    assert!(actions[1]["reason"].is_null());

    // The refusals are failed `lumi` rows for the person.
    let refused: Vec<(String, Option<Uuid>, Option<String>)> = sqlx::query_as(
        "select caller, user_id, error from mcp_calls where ok = 0 order by created_at, rowid",
    )
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(
        refused,
        [
            ("lumi".to_string(), Some(f.owner), Some(undeclared)),
            ("lumi".to_string(), Some(f.owner), Some(nested)),
        ]
    );
}

/// `Issue.lumiActions`: the task's changes by Lumi, with the person's name;
/// Lumi's comment and a person's own call are left out.
#[tokio::test]
async fn a_tasks_lumi_actions_list_its_changes_for_the_person() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let token = &job.token;
    f.ok(
        token,
        "comment",
        json!({"task": "TSK-1", "body": "Starting it again."}),
    )
    .await;
    f.ok(token, "retry_run", json!({"task": "TSK-1"})).await;
    f.refused(
        token,
        "move_task",
        json!({"task": "TSK-1", "status": "done"}),
    )
    .await;
    f.ok(
        token,
        "set_priority",
        json!({"task": "TSK-2", "priority": "high"}),
    )
    .await;
    let person = auth::create_api_token(&f.engine.db, f.owner, "mcp")
        .await
        .unwrap()
        .1;
    f.ok(
        &person,
        "set_priority",
        json!({"task": "TSK-1", "priority": "low"}),
    )
    .await;

    let query = format!(
        r#"{{ issue(id: "{}") {{ lumiActions {{ {ACTION_FIELDS} }} }} }}"#,
        f.tasks[0]
    );
    let data = f
        .gql_as(f.owner, &query)
        .await
        .unwrap_or_else(|error| panic!("lumiActions: {error}"));
    let actions = data["issue"]["lumiActions"].as_array().unwrap();
    assert_eq!(actions.len(), 1, "only the run Lumi started: {actions:?}");
    let action = &actions[0];
    assert_eq!(action["state"], "done");
    assert_eq!(action["text"], "Started TSK-1");
    assert_eq!(action["activity"], "started this task");
    assert_eq!(action["for"], "Rosa Park");
    assert_eq!(action["forMe"], true);
    assert_eq!(action["undo"], "never");
    assert_eq!(action["task"], f.source(f.tasks[0], "TSK-1"));
}

// Undo (part 2b, the parent's D7 with P9 and P11 to P19): a change Lumi made
// offers the inverse person tool call, and `undoLumiAction` runs it as the
// person who presses Undo.

/// The fixture's workflow with the moves back an Undo needs declared (To do →
/// Backlog, In progress → To do), and In progress the Developer's, so that a
/// move into it starts a run (on a task with no repository, which needs no
/// preflight).
const UNDO_WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\nNext: Backlog\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\nNext: To do\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// What an Undo test needs beyond the fixture.
struct Undoable {
    /// TSK-3 in backlog, TSK-4 in todo, TSK-5 in todo; none in a repository.
    tasks: [Uuid; 3],
    /// A milestone TSK-2 starts in, and another one.
    milestones: [Uuid; 2],
    /// The Developer agent, which TSK-1 starts assigned to.
    agent: Uuid,
    /// A workspace note, not archived.
    note: Uuid,
}

async fn seed_milestone(db: &Db, workspace: Uuid, title: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into milestones (id, workspace_id, project_id, title, body, status, target_date, created_at, updated_at) values (?,?,null,?,'','open',null,?,?)")
        .bind(id).bind(workspace).bind(title).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    id
}

async fn seed_note(db: &Db, workspace: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, created_at, updated_at) values (?,?,'workspace','','gotcha','Install jj first','The mirror needs jj.',?,?)")
        .bind(id).bind(workspace).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    id
}

impl Fixture {
    /// The Undo workflow, three more tasks, two milestones, a note; TSK-2
    /// with a body longer than the 4,096 bytes an argument is cut to (P11),
    /// in the first milestone; TSK-1 assigned to the Developer.
    async fn undoable(&self) -> Undoable {
        let db = &self.engine.db;
        self.engine
            .set_workflow(self.workspace, UNDO_WORKFLOW)
            .await
            .unwrap();
        let project: Uuid = sqlx::query_scalar("select project_id from repos where name = 'alpha'")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        let tasks = [
            seed_task(db, self.workspace, Some(project), "TSK-3", "backlog").await,
            seed_task(db, self.workspace, Some(project), "TSK-4", "todo").await,
            seed_task(db, self.workspace, Some(project), "TSK-5", "todo").await,
        ];
        let milestones = [
            seed_milestone(db, self.workspace, "First release").await,
            seed_milestone(db, self.workspace, "Second release").await,
        ];
        sqlx::query("update issues set body = ?, milestone_id = ? where id = ?")
            .bind(long_body())
            .bind(milestones[0])
            .bind(self.tasks[1])
            .execute(&db.pool)
            .await
            .unwrap();
        let agent: Uuid = sqlx::query_scalar("select id from agents where name = 'Developer'")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        sqlx::query("update issues set assignee_type = 'agent', assignee_id = ? where id = ?")
            .bind(agent.to_string())
            .bind(self.tasks[0])
            .execute(&db.pool)
            .await
            .unwrap();
        let note = seed_note(db, self.workspace).await;
        Undoable {
            tasks,
            milestones,
            agent,
            note,
        }
    }

    /// `undoLumiAction` as `user`: the action it returns, or the error.
    async fn undo(&self, user: Uuid, call: Uuid) -> Result<Value, String> {
        let mutation =
            format!(r#"mutation {{ undoLumiAction(callId: "{call}") {{ id state undo }} }}"#);
        self.gql_as(user, &mutation)
            .await
            .map(|data| data["undoLumiAction"].clone())
    }

    /// The newest call to `tool` by `caller`.
    async fn newest_call(&self, caller: &str, tool: &str) -> Uuid {
        sqlx::query_scalar(
            "select id from mcp_calls where caller = ? and tool = ? order by created_at desc, rowid desc limit 1",
        )
        .bind(caller)
        .bind(tool)
        .fetch_one(&self.engine.db.pool)
        .await
        .unwrap_or_else(|error| panic!("no {caller} call to {tool}: {error}"))
    }

    /// Each action of the newest reply: its id and `undo`.
    async fn undo_words(&self) -> Vec<(String, String)> {
        let reply = self.reply_lists(self.owner).await;
        reply["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                let word = |field: &str| a[field].as_str().unwrap().to_string();
                (word("id"), word("undo"))
            })
            .collect()
    }

    /// The word `undo` reads for the call `id` in the newest reply.
    async fn undo_word(&self, id: Uuid) -> String {
        let words = self.undo_words().await;
        words
            .iter()
            .find(|(action, _)| *action == id.to_string())
            .map(|(_, word)| word.clone())
            .unwrap_or_else(|| panic!("{id} is not an action of the reply: {words:?}"))
    }

    /// The ids `Issue.lumiActions` lists for `task`.
    async fn task_action_ids(&self, task: Uuid) -> Vec<String> {
        let query = format!(r#"{{ issue(id: "{task}") {{ lumiActions {{ id undo }} }} }}"#);
        let data = self
            .gql_as(self.owner, &query)
            .await
            .unwrap_or_else(|error| panic!("lumiActions: {error}"));
        data["issue"]["lumiActions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_string())
            .collect()
    }

    /// What the Undo table changes and reads back, all in one value.
    async fn undoable_state(&self, u: &Undoable) -> Value {
        let pool = &self.engine.db.pool;
        type Text = (String, String, String, Option<Uuid>);
        let (priority, title, body, milestone): Text =
            sqlx::query_as("select priority, title, body, milestone_id from issues where id = ?")
                .bind(self.tasks[1])
                .fetch_one(pool)
                .await
                .unwrap();
        let assignee: (Option<String>, Option<String>) =
            sqlx::query_as("select assignee_type, assignee_id from issues where id = ?")
                .bind(self.tasks[0])
                .fetch_one(pool)
                .await
                .unwrap();
        let links: i64 = sqlx::query_scalar(
            "select count(*) from issue_links where issue_id = ? and linked_id = ? and kind = 'after'",
        )
        .bind(u.tasks[1])
        .bind(self.tasks[0])
        .fetch_one(pool)
        .await
        .unwrap();
        let archived: bool =
            sqlx::query_scalar("select archived_at is not null from memories where id = ?")
                .bind(u.note)
                .fetch_one(pool)
                .await
                .unwrap();
        json!({
            "priority": priority,
            "title": title,
            "body": body,
            "milestone": milestone,
            "assignee": [assignee.0, assignee.1],
            "status": self.task_status(u.tasks[0]).await,
            "after": links,
            "note archived": archived,
        })
    }

    async fn live_runs(&self, task: Uuid) -> i64 {
        self.count(
            "select count(*) from runs where issue_id = ? and status in ('queued', 'running')",
            task,
        )
        .await
    }

    /// A person in no workspace the fixture made.
    async fn outsider(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into users (id, name, email, created_at) values (?, 'Bo', 'bo@example.test', ?)")
            .bind(id)
            .bind(Utc::now().to_rfc3339())
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        id
    }
}

fn long_body() -> String {
    format!("The old body. {}", "x".repeat(6000))
}

/// One reversible change of the Undo table: the Lumi call that makes it, the
/// inverse tool a person row is left for, and what it changes in
/// `undoable_state`.
struct Reversible {
    tool: &'static str,
    arguments: Value,
    inverse: &'static str,
    changes: &'static [&'static str],
}

fn reversible(u: &Undoable) -> Vec<Reversible> {
    let change = |tool, arguments, inverse, changes| Reversible {
        tool,
        arguments,
        inverse,
        changes,
    };
    vec![
        change(
            "set_priority",
            json!({"task": "TSK-2", "priority": "urgent"}),
            "set_priority",
            &["priority"],
        ),
        change(
            "update_task",
            json!({"task": "TSK-2", "title": "Parse the format", "body": "A short body."}),
            "update_task",
            &["title", "body"],
        ),
        change(
            "set_milestone",
            json!({"task": "TSK-2", "milestone": u.milestones[1].to_string()}),
            "set_milestone",
            &["milestone"],
        ),
        change(
            "set_assignee",
            json!({"task": "TSK-1", "assignee": "me"}),
            "set_assignee",
            &["assignee"],
        ),
        change(
            "move_task",
            json!({"task": "TSK-3", "status": "todo"}),
            "move_task",
            &["status"],
        ),
        change(
            "add_after",
            json!({"task": "TSK-4", "after": "TSK-1"}),
            "remove_after",
            &["after"],
        ),
        change(
            "archive_note",
            json!({"id": u.note.to_string()}),
            "archive_note",
            &["note archived"],
        ),
    ]
}

/// Done when 1 (B8): each reversible change Lumi makes offers Undo, and
/// `undoLumiAction` puts it back through the same person tool a person would
/// call, as the person who pressed it. The row then reads `undone` and a
/// task's `lumiActions` leaves it out.
#[tokio::test]
async fn undo_puts_each_reversible_change_back_through_the_person_tool() {
    let f = fixture().await;
    let u = f.undoable().await;
    assert_eq!(u.agent.to_string().len(), 36);
    let original = f.undoable_state(&u).await;
    assert_eq!(original["body"], long_body());
    let job = f.asked(f.workspace).await;
    let cases = reversible(&u);
    let mut calls = Vec::new();
    for case in &cases {
        let before = f.undoable_state(&u).await;
        f.ok(&job.token, case.tool, case.arguments.clone()).await;
        let after = f.undoable_state(&u).await;
        for field in case.changes {
            assert_ne!(before[field], after[field], "{} changes {field}", case.tool);
        }
        calls.push(f.newest_call("lumi", case.tool).await);
    }
    f.complete(job.id).await;
    assert_undo_is_stored_by_id(&f, &calls).await;
    for (case, call) in cases.iter().zip(&calls) {
        assert_eq!(f.undo_word(*call).await, "available", "{}", case.tool);
    }
    assert!(f
        .task_action_ids(f.tasks[1])
        .await
        .contains(&calls[0].to_string()));

    for (case, call) in cases.iter().zip(&calls) {
        let undone = f
            .undo(f.owner, *call)
            .await
            .unwrap_or_else(|error| panic!("undo {}: {error}", case.tool));
        assert_eq!(undone["id"], call.to_string(), "{}", case.tool);
        assert_eq!(undone["state"], "done", "{}", case.tool);
        assert_eq!(undone["undo"], "undone", "{}", case.tool);
        assert_eq!(f.undo_word(*call).await, "undone", "{}", case.tool);
    }

    assert_eq!(
        f.undoable_state(&u).await,
        original,
        "every change is put back, the long body whole"
    );
    for task in [f.tasks[0], f.tasks[1], u.tasks[0], u.tasks[1]] {
        let listed = f.task_action_ids(task).await;
        assert!(
            calls.iter().all(|call| !listed.contains(&call.to_string())),
            "an undone change is left out of Issue.lumiActions: {listed:?}"
        );
    }
    assert_each_inverse_is_a_person_row(&f, &cases).await;
}

/// The stored undo names things by id, never by key (P11), and keeps the long
/// body whole.
async fn assert_undo_is_stored_by_id(f: &Fixture, calls: &[Uuid]) {
    for call in calls {
        let stored: Option<String> = sqlx::query_scalar("select undo from mcp_calls where id = ?")
            .bind(call)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
        let stored = stored.unwrap_or_else(|| panic!("{call} stores no undo"));
        let undo: Value = serde_json::from_str(&stored).unwrap();
        assert!(undo["tool"].is_string(), "{undo}");
        assert!(undo["arguments"].is_object(), "{undo}");
        for name in ["task", "after", "id"] {
            if let Some(named) = undo["arguments"].get(name) {
                let named = named.as_str().unwrap_or_default();
                assert!(Uuid::try_parse(named).is_ok(), "ids, not keys: {undo}");
            }
        }
    }
    let update: String = sqlx::query_scalar("select undo from mcp_calls where id = ?")
        .bind(calls[1])
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert!(update.contains(&long_body()), "the old body is not cut");
}

/// Each inverse ran as the owner and left a working `person` row (P13).
async fn assert_each_inverse_is_a_person_row(f: &Fixture, cases: &[Reversible]) {
    let rows: Vec<(String, Option<Uuid>, bool)> = sqlx::query_as(
        "select tool, user_id, ok from mcp_calls where caller = 'person' order by created_at, rowid",
    )
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    let tools: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    let inverses: Vec<&str> = cases.iter().map(|case| case.inverse).collect();
    assert_eq!(tools, inverses);
    for (tool, user, ok) in &rows {
        assert_eq!(*user, Some(f.owner), "{tool}");
        assert!(ok, "{tool}");
    }
}

/// B9: an action is undone once; a second Undo is refused.
#[tokio::test]
async fn a_second_undo_is_refused() {
    let f = fixture().await;
    f.undoable().await;
    let job = f.asked(f.workspace).await;
    f.ok(
        &job.token,
        "set_priority",
        json!({"task": "TSK-2", "priority": "urgent"}),
    )
    .await;
    f.complete(job.id).await;
    let call = f.newest_call("lumi", "set_priority").await;
    f.undo(f.owner, call).await.unwrap();
    let again = f.undo(f.owner, call).await;
    assert_eq!(again, Err("this action was already undone".to_string()));
    let priority: String = sqlx::query_scalar("select priority from issues where id = ?")
        .bind(f.tasks[1])
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(priority, "medium");
    let inverses: i64 =
        sqlx::query_scalar("select count(*) from mcp_calls where caller = 'person'")
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(inverses, 1, "the second Undo ran nothing");
}

/// B9 (P12, P16): a change that cannot be put back by a call offers no
/// Undo: a move that started a run, an `add_after` on a link that was there,
/// a `remove_after` that started a run.
#[tokio::test]
async fn a_change_that_started_a_run_or_added_nothing_offers_no_undo() {
    let f = fixture().await;
    let u = f.undoable().await;
    let pool = &f.engine.db.pool;
    // TSK-4 already comes after TSK-1.
    sqlx::query(
        "insert into issue_links (issue_id, linked_id, kind, created_at) values (?, ?, 'after', ?)",
    )
    .bind(u.tasks[1])
    .bind(f.tasks[0])
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .unwrap();
    let job = f.asked(f.workspace).await;

    let moved = f
        .ok(
            &job.token,
            "move_task",
            json!({"task": "TSK-5", "status": "in_progress"}),
        )
        .await;
    assert!(
        moved["started"].is_object(),
        "the move started a run: {moved}"
    );
    let move_call = f.newest_call("lumi", "move_task").await;

    f.ok(
        &job.token,
        "add_after",
        json!({"task": "TSK-4", "after": "TSK-1"}),
    )
    .await;
    let add_call = f.newest_call("lumi", "add_after").await;

    // TSK-3, in the Developer's status, waits on TSK-2 and so has no run.
    sqlx::query("update issues set status = 'in_progress' where id = ?")
        .bind(u.tasks[0])
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "insert into issue_links (issue_id, linked_id, kind, created_at) values (?, ?, 'after', ?)",
    )
    .bind(u.tasks[0])
    .bind(f.tasks[1])
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(f.live_runs(u.tasks[0]).await, 0);
    f.ok(
        &job.token,
        "remove_after",
        json!({"task": "TSK-3", "after": "TSK-2"}),
    )
    .await;
    assert_eq!(
        f.live_runs(u.tasks[0]).await,
        1,
        "the removal started a run"
    );
    let remove_call = f.newest_call("lumi", "remove_after").await;
    f.complete(job.id).await;

    assert_eq!(
        f.undo_word(move_call).await,
        "none",
        "a run is not put back"
    );
    assert_eq!(
        f.undo_word(add_call).await,
        "none",
        "Undo would remove a link Lumi did not add"
    );
    assert_eq!(f.undo_word(remove_call).await, "none", "P16");
    let refused = f.undo(f.owner, move_call).await;
    assert_eq!(refused, Err("this action has no Undo".to_string()));
}

/// Done when 1 and B9: a cancelled run offers no Undo, and pressing it is
/// refused.
#[tokio::test]
async fn a_cancelled_run_offers_no_undo() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    f.ok(&job.token, "retry_run", json!({"task": "TSK-1"}))
        .await;
    f.ok(&job.token, "cancel_run", json!({"task": "TSK-1"}))
        .await;
    let cancel = f.newest_call("lumi", "cancel_run").await;
    f.complete(job.id).await;
    assert_eq!(f.undo_word(cancel).await, "never");
    let refused = f.undo(f.owner, cancel).await;
    assert_eq!(refused, Err("this action has no Undo".to_string()));
    assert_eq!(f.undo_word(cancel).await, "never");
}

/// Done when 2 (B9): an Undo the workflow refuses, because the document
/// changed between the move and the Undo, says why and leaves the action
/// available.
#[tokio::test]
async fn an_undo_the_workflow_refuses_leaves_the_action_available() {
    let f = fixture().await;
    let u = f.undoable().await;
    let job = f.asked(f.workspace).await;
    f.ok(
        &job.token,
        "move_task",
        json!({"task": "TSK-3", "status": "todo"}),
    )
    .await;
    let call = f.newest_call("lumi", "move_task").await;
    f.complete(job.id).await;
    assert_eq!(f.undo_word(call).await, "available");

    // The fixture's workflow does not declare To do → Backlog.
    f.engine.set_workflow(f.workspace, WORKFLOW).await.unwrap();
    let refused = f
        .undo(f.owner, call)
        .await
        .expect_err("the workflow no longer declares the move back");
    assert_eq!(f.task_status(u.tasks[0]).await, "todo");
    assert_eq!(
        f.undo_word(call).await,
        "available",
        "released for another try"
    );
    assert!(f
        .task_action_ids(u.tasks[0])
        .await
        .contains(&call.to_string()));

    // The refusal is the one the person tool gives a person making the move.
    let person = auth::create_api_token(&f.engine.db, f.owner, "mcp")
        .await
        .unwrap()
        .1;
    let by_hand = f
        .refused(
            &person,
            "move_task",
            json!({"task": "TSK-3", "status": "backlog"}),
        )
        .await;
    assert_eq!(refused, by_hand);
}

/// B9 (P13): Undo is only for Lumi's calls, pressed by a member of the
/// call's workspace; anything else is "no such action".
#[tokio::test]
async fn undo_by_an_outsider_or_on_a_persons_call_is_no_such_action() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    f.ok(
        &job.token,
        "set_priority",
        json!({"task": "TSK-2", "priority": "urgent"}),
    )
    .await;
    let lumi = f.newest_call("lumi", "set_priority").await;
    f.complete(job.id).await;

    let outsider = f.outsider().await;
    assert_eq!(
        f.undo(outsider, lumi).await,
        Err("no such action".to_string())
    );
    assert_eq!(f.undo_word(lumi).await, "available", "nothing was claimed");

    let person = auth::create_api_token(&f.engine.db, f.owner, "mcp")
        .await
        .unwrap()
        .1;
    f.ok(
        &person,
        "set_priority",
        json!({"task": "TSK-1", "priority": "low"}),
    )
    .await;
    let own = f.newest_call("person", "set_priority").await;
    assert_eq!(
        f.undo(f.owner, own).await,
        Err("no such action".to_string())
    );
    assert_eq!(
        f.undo(f.owner, Uuid::now_v7()).await,
        Err("no such action".to_string())
    );
}
