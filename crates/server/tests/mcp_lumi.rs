//! Acceptance tests for "Lumi reads through the person tools" (part 1a): a
//! Lumi question's job is handed a token `hlt_…` that is the asking person,
//! marked as Lumi, offered only the person tools that read.
//!
//! What these tests fix (see the task's plan, "Contracts / Interfaces"):
//! - The token is `hlt_<job id, simple hex>_<hex HMAC-SHA256(mcp_run_token_key,
//!   "lumi:" ++ job id bytes)>`, handed out in the claimed job's spec as
//!   `mcp_token`, and alive only while the `lumi` job is `running`.
//! - It lists exactly the fifteen reading person tools; anything else is a
//!   JSON-RPC `-32602`. It opens nothing but `/mcp`.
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
use hulahoop_server::auth::CurrentUser;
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

    async fn count(&self, sql: &str, id: Uuid) -> i64 {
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
async fn a_lumi_token_lists_exactly_the_reading_person_tools() {
    let f = fixture().await;
    let job = f.asked(f.workspace).await;
    let (status, body) = f.rpc(&job.token, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{body}");
    let mut listed = tool_names(&body);
    listed.sort();
    assert_eq!(listed, READING_TOOLS);

    // A run's tool and a person's changing tool are not this token's.
    for (tool, args) in [
        ("record_verdict", json!({"verdict": "done"})),
        (
            "move_task",
            json!({"task": "TSK-2", "status": "todo", "workspace": f.workspace.to_string()}),
        ),
    ] {
        let result = f.call(&job.token, tool, args).await;
        assert_eq!(result["rpc_error"]["code"], -32602, "{tool}: {result}");
    }
    let status: String = sqlx::query_scalar("select status from issues where id = ?")
        .bind(f.tasks[1])
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(status, "backlog");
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
