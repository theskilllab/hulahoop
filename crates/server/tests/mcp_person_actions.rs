//! Acceptance tests for the person tools Lumi's use cases need: changing a
//! task (`update_task`, `set_milestone`, `set_assignee`, `abandon_task`),
//! naming what those take (`list_milestones`, `list_agents`), and reading
//! costs and how a run ended (`read_costs`, `read_run`).
//!
//! What these tests fix (see the task's plan and `docs/MCP.md`):
//! - Each tool works for a person and is not a run's: a run token's call is a
//!   JSON-RPC `-32602` and its `tools/list` names none of them.
//! - A change through a tool leaves the same rows as the app's mutation.
//! - `read_costs` is Cost control's report, split by project as well.
//! - `read_run` says why a run failed or was stopped.
//! - Nothing reaches a workspace the caller is not a member of.

use async_graphql::Request;
use chrono::{DateTime, Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-person-actions";

const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

const NEW_TOOLS: [&str; 12] = [
    "abandon_task",
    "accept_split",
    "list_agents",
    "list_milestones",
    "plan_again",
    "read_costs",
    "read_effort",
    "read_run",
    "read_split",
    "set_assignee",
    "set_milestone",
    "update_task",
];

/// A task's title, body, milestone, assignee type and id, status and
/// abandon reason.
type IssueRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
);

/// An event's kind, from and to statuses, and actor.
type EventRow = (String, Option<String>, Option<String>, Option<String>);

/// The error a run tool writes when it could not reach the tools; the
/// runner's completion files it under `runner`.
const HOST_FAILURE: &str = "the run could not reach Hulahoop's tools: the endpoint answered 401. \
     The agent was not started, so nothing was spent and the task stays where it is.";

/// The caller's workspace with two projects, two agents and a milestone, and
/// a second workspace the caller is not a member of.
struct Fixture {
    base: String,
    workspace: Uuid,
    owner: Uuid,
    /// The Developer and the Reviewer.
    developer: Uuid,
    reviewer: Uuid,
    /// Alpha and Beta.
    projects: [Uuid; 2],
    /// "Launch", in the caller's workspace.
    milestone: Uuid,
    /// TSK-1 (Alpha) and TSK-2 (Beta), in progress; TSK-3 (Alpha) and
    /// TSK-4 (Alpha), in the backlog and alike.
    tasks: [Uuid; 4],
    /// The Developer's finished, succeeded run on TSK-1.
    succeeded: Uuid,
    /// The Reviewer's queued run on TSK-1.
    live: Uuid,
    foreign: Foreign,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
}

/// What sits in the workspace the caller does not belong to.
struct Foreign {
    workspace: Uuid,
    agent: Uuid,
    milestone: Uuid,
    /// ELS-1.
    task: Uuid,
    run: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn seed_agents(db: &Db, workspace: Uuid, then: &str) -> (Uuid, Uuid) {
    let (developer, reviewer) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, agents_md, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x','Secret instructions.',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
    }
    (developer, reviewer)
}

async fn seed_projects(db: &Db, workspace: Uuid, then: &str) -> [Uuid; 2] {
    let projects = [Uuid::now_v7(), Uuid::now_v7()];
    for (id, name) in projects.iter().zip(["Alpha", "Beta"]) {
        sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,?,?)")
            .bind(id)
            .bind(workspace)
            .bind(name)
            .bind(then)
            .execute(&db.pool)
            .await
            .unwrap();
    }
    projects
}

async fn seed_task(
    db: &Db,
    workspace: Uuid,
    project: Option<Uuid>,
    key: &str,
    status: &str,
    then: &str,
) -> Uuid {
    let id = Uuid::now_v7();
    let number = key.rsplit('-').next().unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,null,?,?,?,'The body.',?,?,?)")
        .bind(id).bind(workspace).bind(project).bind(key).bind(number.parse::<i64>().unwrap())
        .bind(format!("Task {key}")).bind(status).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    id
}

async fn seed_milestone(db: &Db, workspace: Uuid, title: &str, then: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into milestones (id, workspace_id, project_id, title, status, target_date, created_at, updated_at) values (?,?,null,?,'open','2027-01-31',?,?)")
        .bind(id).bind(workspace).bind(title).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    id
}

async fn seed_foreign(db: &Db, then: &str) -> Foreign {
    let workspace = Uuid::now_v7();
    // Newer than the caller's: the oldest workspace is the primary one, which
    // a tool left without `workspace` reads.
    let created = (Utc::now() + Duration::minutes(1)).to_rfc3339();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?, 'Elsewhere', 'elsewhere', 'ELS', ?)")
        .bind(workspace).bind(created).execute(&db.pool).await.unwrap();
    let agent = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Stranger','pi','opencode-go/model-x',?,?)")
        .bind(agent).bind(workspace).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    let milestone = seed_milestone(db, workspace, "Hidden milestone", then).await;
    let task = seed_task(db, workspace, None, "ELS-1", "in_progress", then).await;
    let run = Uuid::now_v7();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, error, failure_category, created_at, finished_at) values (?,?,null,?,1,'main','prompt','/tmp/els','failed','model-x','Hidden failure.','auth',?,?)")
        .bind(run).bind(task).bind(agent).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    Foreign {
        workspace,
        agent,
        milestone,
        task,
        run,
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-person-actions-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner: Uuid = sqlx::query_scalar("select user_id from workspace_members limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let then = (Utc::now() - Duration::seconds(30)).to_rfc3339();
    let (developer, reviewer) = seed_agents(&db, workspace, &then).await;
    let projects = seed_projects(&db, workspace, &then).await;
    let milestone = seed_milestone(&db, workspace, "Launch", &then).await;
    let tasks = [
        seed_task(
            &db,
            workspace,
            Some(projects[0]),
            "TSK-1",
            "in_progress",
            &then,
        )
        .await,
        seed_task(
            &db,
            workspace,
            Some(projects[1]),
            "TSK-2",
            "in_progress",
            &then,
        )
        .await,
        seed_task(&db, workspace, Some(projects[0]), "TSK-3", "backlog", &then).await,
        seed_task(&db, workspace, Some(projects[0]), "TSK-4", "backlog", &then).await,
    ];
    let succeeded = Uuid::now_v7();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, actual_model, summary, model_turns, tool_calls, tokens_in, tokens_out, cache_read_tokens, cache_write_tokens, api_equivalent_usd, actual_cost_usd, cost_source, started_at, created_at, finished_at) values (?,?,null,?,1,'main','prompt',?,'succeeded','model-x','model-x-2026','Built it.',7,12,1000,200,300,40,0.5,0.0,'estimated',?,?,?)")
        .bind(succeeded).bind(tasks[0]).bind(developer)
        .bind(dir.join("runs/dev").to_string_lossy().to_string()).bind(&then).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    let foreign = seed_foreign(&db, &then).await;
    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    let live = engine
        .start_run(tasks[0], Some(reviewer), None)
        .await
        .unwrap()
        .id;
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
        workspace,
        owner,
        developer,
        reviewer,
        projects,
        milestone,
        tasks,
        succeeded,
        live,
        foreign,
        engine,
        http: reqwest::Client::new(),
        dir,
    }
}

impl Fixture {
    async fn run_token(&self, run: Uuid) -> String {
        let res = self
            .http
            .get(format!("{}/internal/runs/{run}/spec", self.base))
            .bearer_auth(SERVER_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let spec: Value = res.json().await.unwrap();
        spec["mcp_token"].as_str().unwrap().to_string()
    }

    async fn person_token(&self) -> String {
        auth::create_api_token(&self.engine.db, self.owner, "mcp")
            .await
            .unwrap()
            .1
    }

    async fn rpc(&self, bearer: &str, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let res = self
            .http
            .post(format!("{}/mcp", self.base))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .bearer_auth(bearer)
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        res.json().await.unwrap()
    }

    /// `tools/call`; the `result`, or `{"rpc_error": ..}`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let body = self
            .rpc(
                bearer,
                "tools/call",
                json!({"name": tool, "arguments": arguments}),
            )
            .await;
        if body["error"].is_object() {
            return json!({"rpc_error": body["error"]});
        }
        body["result"].clone()
    }

    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], false, "{tool} {arguments}: {result}");
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool}: no text block: {result}"));
        serde_json::from_str(text).unwrap_or_else(|_| panic!("{tool}: text is not JSON: {text}"))
    }

    /// A refusal: `isError: true` with a sentence, or a JSON-RPC error.
    async fn refused(&self, bearer: &str, tool: &str, arguments: Value) -> String {
        let result = self.call(bearer, tool, arguments.clone()).await;
        if result["rpc_error"].is_object() {
            let message = result["rpc_error"]["message"].as_str().unwrap_or_default();
            // A tool the person does not have refuses everything; that proves nothing.
            assert!(
                !message.contains("there is no tool named"),
                "{tool} is not a person's tool: {message}"
            );
            return message.to_string();
        }
        assert_eq!(
            result["isError"], true,
            "{tool} {arguments} should be refused: {result}"
        );
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    async fn tool_names(&self, bearer: &str) -> Vec<String> {
        let body = self.rpc(bearer, "tools/list", json!({})).await;
        body["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools: {body}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    /// The app's GraphQL, as the workspace's owner.
    async fn gql(&self, query: String) -> Value {
        let request = Request::new(query).data(CurrentUser { id: self.owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()
    }

    async fn complete(&self, run: Uuid, completion: Value) {
        let res = self
            .http
            .post(format!("{}/internal/runs/{run}/complete", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&completion)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
    }

    /// What a change leaves on a task: its row, its comments and its events,
    /// without ids and times.
    async fn record(&self, task: Uuid) -> Value {
        let issue: IssueRow =
            sqlx::query_as("select title, body, hex(milestone_id), assignee_type, assignee_id, status, abandon_reason from issues where id = ?")
                .bind(task).fetch_one(&self.engine.db.pool).await.unwrap();
        let comments: Vec<(String, Option<String>, String)> = sqlx::query_as(
            "select author_type, author_id, body from comments where issue_id = ? order by created_at, rowid",
        )
        .bind(task)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap();
        let events: Vec<EventRow> = sqlx::query_as(
            "select kind, from_status, to_status, hex(actor_id) from issue_events where issue_id = ? order by created_at, rowid",
        )
        .bind(task)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap();
        json!({"issue": issue, "comments": comments, "events": events})
    }
}

fn close(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

// --- Done when 1: a person's, never a run's ---------------------------------

#[tokio::test]
async fn a_run_token_neither_lists_nor_calls_the_new_tools() {
    let f = fixture().await;
    // The refusal below means something only once a person has the tools.
    let person = f.tool_names(&f.person_token().await).await;
    for tool in NEW_TOOLS {
        assert!(
            person.iter().any(|name| name == tool),
            "a person misses {tool}"
        );
    }
    let token = f.run_token(f.live).await;
    let listed = f.tool_names(&token).await;
    for tool in NEW_TOOLS {
        assert!(
            !listed.iter().any(|name| name == tool),
            "a run lists {tool}"
        );
    }
    let calls = [
        ("update_task", json!({"task": "TSK-1", "title": "Sneaky"})),
        (
            "set_milestone",
            json!({"task": "TSK-1", "milestone": f.milestone.to_string()}),
        ),
        ("set_assignee", json!({"task": "TSK-1", "assignee": "none"})),
        (
            "abandon_task",
            json!({"task": "TSK-1", "reason": "Sneaky."}),
        ),
        ("list_milestones", json!({})),
        ("list_agents", json!({})),
        ("read_costs", json!({"period": "7d"})),
        ("read_run", json!({"run": f.succeeded.to_string()})),
        ("read_effort", json!({"task": "TSK-1"})),
        ("accept_split", json!({"task": "TSK-1"})),
        ("plan_again", json!({"task": "TSK-1"})),
        ("read_split", json!({"task": "TSK-1"})),
        ("reject_split", json!({"task": "TSK-1"})),
    ];
    for (tool, args) in calls {
        let result = f.call(&token, tool, args).await;
        assert_eq!(result["rpc_error"]["code"], -32602, "{tool}: {result}");
    }
    let (title, status): (String, String) =
        sqlx::query_as("select title, status from issues where id = ?")
            .bind(f.tasks[0])
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(
        (title.as_str(), status.as_str()),
        ("Task TSK-1", "in_progress")
    );
}

#[tokio::test]
async fn a_person_token_lists_the_new_tools() {
    let f = fixture().await;
    let token = f.person_token().await;
    let listed = f.tool_names(&token).await;
    for tool in NEW_TOOLS {
        assert!(
            listed.iter().any(|name| name == tool),
            "a person misses {tool}: {listed:?}"
        );
    }
}

#[tokio::test]
async fn update_task_changes_the_title_and_the_body() {
    let f = fixture().await;
    let token = f.person_token().await;
    let changed = f
        .ok(
            &token,
            "update_task",
            json!({"task": "TSK-1", "title": "  A   clearer\ttitle ", "body": "  Kept as given.\n"}),
        )
        .await;
    assert_eq!(
        changed,
        json!({"key": "TSK-1", "title": "A clearer title", "body": "  Kept as given.\n"})
    );
    // Only the title: the body stays.
    let titled = f
        .ok(
            &token,
            "update_task",
            json!({"task": "TSK-1", "title": "Short"}),
        )
        .await;
    assert_eq!(titled["body"], "  Kept as given.\n");
    let read = f.ok(&token, "read_task", json!({"task": "TSK-1"})).await;
    assert_eq!(read["title"], "Short");

    let neither = f
        .refused(&token, "update_task", json!({"task": "TSK-1"}))
        .await;
    assert!(!neither.is_empty());
    let blank = f
        .refused(
            &token,
            "update_task",
            json!({"task": "TSK-1", "title": "  \t "}),
        )
        .await;
    assert!(blank.contains("a task needs a title"), "{blank}");
    let read = f.ok(&token, "read_task", json!({"task": "TSK-1"})).await;
    assert_eq!(read["title"], "Short");
}

#[tokio::test]
async fn set_milestone_sets_and_clears_and_read_task_shows_it() {
    let f = fixture().await;
    let token = f.person_token().await;
    let set = f
        .ok(
            &token,
            "set_milestone",
            json!({"task": "TSK-1", "milestone": f.milestone.to_string()}),
        )
        .await;
    assert_eq!(
        set,
        json!({"key": "TSK-1", "milestone": {"id": f.milestone, "title": "Launch"}})
    );
    let read = f.ok(&token, "read_task", json!({"task": "TSK-1"})).await;
    assert_eq!(
        read["milestone"],
        json!({"id": f.milestone, "title": "Launch"})
    );

    let cleared = f
        .ok(
            &token,
            "set_milestone",
            json!({"task": "TSK-1", "milestone": "none"}),
        )
        .await;
    assert_eq!(cleared, json!({"key": "TSK-1", "milestone": null}));
    let read = f.ok(&token, "read_task", json!({"task": "TSK-1"})).await;
    assert!(read["milestone"].is_null(), "{read}");
    assert!(read.as_object().unwrap().contains_key("milestone"));

    // The argument is required: clearing is never by accident.
    let missing = f
        .call(&token, "set_milestone", json!({"task": "TSK-1"}))
        .await;
    assert_eq!(missing["rpc_error"]["code"], -32602, "{missing}");
    let unknown = Uuid::now_v7().to_string();
    f.refused(
        &token,
        "set_milestone",
        json!({"task": "TSK-1", "milestone": unknown}),
    )
    .await;
}

#[tokio::test]
async fn set_assignee_takes_an_agent_me_or_none() {
    let f = fixture().await;
    let token = f.person_token().await;
    let agent = f
        .ok(
            &token,
            "set_assignee",
            json!({"task": "TSK-2", "assignee": f.developer.to_string()}),
        )
        .await;
    assert_eq!(agent["key"], "TSK-2");
    assert_eq!(
        agent["assignee"],
        json!({"type": "agent", "id": f.developer.to_string(), "name": "Developer"})
    );
    let read = f.ok(&token, "read_task", json!({"task": "TSK-2"})).await;
    assert_eq!(read["assignee"], agent["assignee"]);

    let me = f
        .ok(
            &token,
            "set_assignee",
            json!({"task": "TSK-2", "assignee": "me"}),
        )
        .await;
    assert_eq!(me["assignee"]["type"], "human", "{me}");

    let none = f
        .ok(
            &token,
            "set_assignee",
            json!({"task": "TSK-2", "assignee": "none"}),
        )
        .await;
    assert_eq!(none, json!({"key": "TSK-2", "assignee": null}));
    let read = f.ok(&token, "read_task", json!({"task": "TSK-2"})).await;
    assert!(read["assignee"].is_null(), "{read}");
    assert!(read.as_object().unwrap().contains_key("assignee"));

    let missing = f
        .call(&token, "set_assignee", json!({"task": "TSK-2"}))
        .await;
    assert_eq!(missing["rpc_error"]["code"], -32602, "{missing}");
    f.refused(
        &token,
        "set_assignee",
        json!({"task": "TSK-2", "assignee": "nobody"}),
    )
    .await;
}

#[tokio::test]
async fn abandon_task_cancels_it_and_says_why() {
    let f = fixture().await;
    let token = f.person_token().await;
    let blank = f
        .refused(
            &token,
            "abandon_task",
            json!({"task": "TSK-3", "reason": "   "}),
        )
        .await;
    assert!(blank.contains("say why the task is abandoned"), "{blank}");
    let missing = f
        .call(&token, "abandon_task", json!({"task": "TSK-3"}))
        .await;
    assert_eq!(missing["rpc_error"]["code"], -32602, "{missing}");

    let done = f
        .ok(
            &token,
            "abandon_task",
            json!({"task": "TSK-3", "reason": "  Not worth it.  "}),
        )
        .await;
    assert_eq!(done, json!({"key": "TSK-3", "status": "cancelled"}));
    let reason: Option<String> =
        sqlx::query_scalar("select abandon_reason from issues where id = ?")
            .bind(f.tasks[2])
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(reason.as_deref(), Some("Not worth it."));
}

#[tokio::test]
async fn list_milestones_and_list_agents_name_what_the_tools_take() {
    let f = fixture().await;
    let token = f.person_token().await;
    let milestones = f.ok(&token, "list_milestones", json!({})).await;
    assert_eq!(
        milestones,
        json!({"milestones": [{"id": f.milestone, "title": "Launch", "status": "open",
                               "project": null, "target_date": "2027-01-31"}]})
    );
    let agents = f.ok(&token, "list_agents", json!({})).await;
    let rows = agents["agents"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{agents}");
    for (id, name) in [(f.developer, "Developer"), (f.reviewer, "Reviewer")] {
        let row = rows
            .iter()
            .find(|row| row["id"] == id.to_string())
            .unwrap_or_else(|| panic!("{name} is missing: {agents}"));
        assert_eq!(
            row,
            &json!({"id": id, "name": name, "adapter": "pi", "model": "opencode-go/model-x"})
        );
    }
    let text = agents.to_string();
    assert!(!text.contains("Secret instructions."), "{text}");
    assert!(!text.contains("connector"), "{text}");
    let named = f
        .ok(
            &token,
            "list_agents",
            json!({"workspace": f.workspace.to_string()}),
        )
        .await;
    assert_eq!(named, agents);
}

// --- Done when 2: the same record as the app --------------------------------

/// Makes one change through the tool on TSK-3 and through the app's mutation
/// on TSK-4, from the same starting state, and compares what each left.
async fn same_record(f: &Fixture, token: &str, tool: &str, args: Value, mutation: String) {
    let mut args = args;
    args["task"] = json!("TSK-3");
    f.ok(token, tool, args).await;
    f.gql(mutation).await;
    let (tool_row, app_row) = (f.record(f.tasks[2]).await, f.record(f.tasks[3]).await);
    assert_eq!(tool_row, app_row, "{tool} left another record than the app");
}

#[tokio::test]
async fn a_change_through_a_tool_leaves_the_same_record_as_the_app() {
    let f = fixture().await;
    let token = f.person_token().await;
    let b = f.tasks[3];
    let steps = [
        (
            "update_task",
            json!({"title": "Clear title"}),
            format!(r#"mutation {{ updateIssue(id: "{b}", title: "Clear title") {{ id }} }}"#),
        ),
        (
            "update_task",
            json!({"body": "Clear body."}),
            format!(r#"mutation {{ updateIssue(id: "{b}", body: "Clear body.") {{ id }} }}"#),
        ),
        (
            "set_milestone",
            json!({"milestone": f.milestone.to_string()}),
            format!(
                r#"mutation {{ setIssueMilestone(issueId: "{b}", milestoneId: "{}") {{ id }} }}"#,
                f.milestone
            ),
        ),
        (
            "set_milestone",
            json!({"milestone": "none"}),
            format!(
                r#"mutation {{ setIssueMilestone(issueId: "{b}", milestoneId: null) {{ id }} }}"#
            ),
        ),
        (
            "set_assignee",
            json!({"assignee": f.developer.to_string()}),
            format!(
                r#"mutation {{ updateIssue(id: "{b}", assigneeType: "agent", assigneeId: "{}") {{ id }} }}"#,
                f.developer
            ),
        ),
        (
            "set_assignee",
            json!({"assignee": "me"}),
            format!(r#"mutation {{ updateIssue(id: "{b}", assigneeType: "human") {{ id }} }}"#),
        ),
        (
            "set_assignee",
            json!({"assignee": "none"}),
            format!(r#"mutation {{ updateIssue(id: "{b}", assigneeType: null) {{ id }} }}"#),
        ),
        (
            "abandon_task",
            json!({"reason": "Not worth it."}),
            format!(
                r#"mutation {{ abandonIssue(issueId: "{b}", reason: "Not worth it.") {{ id }} }}"#
            ),
        ),
    ];
    for (tool, args, mutation) in steps {
        same_record(&f, &token, tool, args, mutation).await;
    }
    let record = f.record(f.tasks[2]).await;
    assert_eq!(record["issue"][5], "cancelled", "{record}");
    assert!(
        record["comments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c[0] == "human"
                && c[1] == f.owner.to_string()
                && c[2] == "Abandoned: Not worth it."),
        "{record}"
    );
}

// --- Done when 3: the cost tool's totals are Cost control's -----------------

async fn seed_run(
    f: &Fixture,
    task: Uuid,
    status: &str,
    usd: Option<f64>,
    finished: DateTime<Utc>,
) {
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, base_bookmark, prompt_revision, artifact_dir, status, model, tokens_in, tokens_out, cache_read_tokens, cache_write_tokens, api_equivalent_usd, started_at, finished_at, created_at) values (?,?,null,?,'main','prompt','/tmp',?,'model-x',100,20,30,4,?,?,?,?)")
        .bind(Uuid::now_v7()).bind(task).bind(f.developer).bind(status).bind(usd)
        .bind(finished - Duration::minutes(5)).bind(finished).bind(finished)
        .execute(&f.engine.db.pool).await.unwrap();
}

/// Finished runs over both projects, a task with no project, today and
/// yesterday, some without a price.
async fn seed_costs(f: &Fixture) {
    let then = Utc::now().to_rfc3339();
    let loose = seed_task(
        &f.engine.db,
        f.workspace,
        None,
        "TSK-5",
        "in_progress",
        &then,
    )
    .await;
    let (now, yesterday) = (
        Utc::now() - Duration::seconds(5),
        Utc::now() - Duration::days(1),
    );
    seed_run(f, f.tasks[0], "succeeded", Some(0.25), now).await;
    seed_run(f, f.tasks[0], "failed", Some(0.125), yesterday).await;
    seed_run(f, f.tasks[1], "succeeded", None, now).await;
    seed_run(f, f.tasks[1], "cancelled", Some(1.0), yesterday).await;
    seed_run(f, loose, "succeeded", Some(2.0), now).await;
    seed_run(f, loose, "failed", None, yesterday).await;
}

/// Asserts a `spend` object is the report's `Totals` under the tool's names.
fn assert_spend(spend: &Value, totals: &Value, what: &str) {
    for (ours, theirs) in [
        ("runs", "runs"),
        ("succeeded", "succeeded"),
        ("failed", "failed"),
        ("cancelled", "cancelled"),
        ("tokens_in", "tokensIn"),
        ("tokens_out", "tokensOut"),
        ("cache_read", "cacheRead"),
        ("cache_write", "cacheWrite"),
        ("cost_usd", "equivalentUsd"),
        ("priced_runs", "knownCostRuns"),
    ] {
        assert!(
            close(&spend[ours], &totals[theirs]),
            "{what}: {ours} is {} where Cost control says {theirs} {}",
            spend[ours],
            totals[theirs]
        );
    }
    let unpriced = totals["runs"].as_i64().unwrap() - totals["knownCostRuns"].as_i64().unwrap();
    assert_eq!(spend["unpriced_runs"], unpriced, "{what}: unpriced_runs");
}

/// Sums a field over rows.
fn sum(rows: &[&Value], field: &str) -> f64 {
    rows.iter().map(|row| row[field].as_f64().unwrap()).sum()
}

fn assert_rows_sum_to(rows: &[&Value], spend: &Value, what: &str) {
    for field in [
        "runs",
        "succeeded",
        "failed",
        "cancelled",
        "tokens_in",
        "tokens_out",
        "cache_read",
        "cache_write",
        "cost_usd",
        "priced_runs",
        "unpriced_runs",
    ] {
        let total = spend[field].as_f64().unwrap();
        assert!(
            (sum(rows, field) - total).abs() < 1e-9,
            "{what}: {field} rows sum to {} not {total}",
            sum(rows, field)
        );
    }
}

#[tokio::test]
async fn read_costs_totals_equal_cost_control() {
    let f = fixture().await;
    seed_costs(&f).await;
    let token = f.person_token().await;
    let costs = f.ok(&token, "read_costs", json!({"period": "7d"})).await;
    let report = f
        .gql(format!(
            r#"{{ costReport(workspaceId: "{}", period: "7d") }}"#,
            f.workspace
        ))
        .await["costReport"]
        .clone();

    assert_eq!(costs["period"], "7d");
    assert_eq!(costs["basis"], "api_rates");
    let note = costs["note"].as_str().unwrap_or_default();
    assert!(
        note.contains("estimate") && note.contains("API rates"),
        "{note}"
    );
    assert_spend(&costs["total"], &report["current"], "total");
    assert_eq!(costs["total"]["unpriced_runs"], 2, "{costs}");

    let days = costs["days"].as_array().unwrap();
    let daily = report["daily"].as_array().unwrap();
    assert_eq!(days.len(), daily.len(), "{costs}");
    assert!(days.len() >= 2, "two days of runs: {costs}");
    for day in daily {
        let label = &day["label"];
        let ours = days
            .iter()
            .find(|d| &d["day"] == label)
            .unwrap_or_else(|| panic!("read_costs misses the day {label}: {costs}"));
        assert_spend(ours, day, &format!("day {label}"));
    }
    assert_projects(&costs);
    let alpha = costs["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["project"]["name"] == "Alpha")
        .unwrap();
    assert_eq!(alpha["project"]["id"], f.projects[0].to_string(), "{costs}");
}

fn assert_projects(costs: &Value) {
    let projects: Vec<&Value> = costs["projects"].as_array().unwrap().iter().collect();
    assert_rows_sum_to(&projects, &costs["total"], "projects");
    let names: Vec<&Value> = projects.iter().map(|p| &p["project"]).collect();
    assert!(names.iter().any(|p| p["name"] == "Alpha"), "{costs}");
    assert!(names.iter().any(|p| p["name"] == "Beta"), "{costs}");
    assert!(
        names.iter().any(|p| p.is_null()),
        "a task with no project: {costs}"
    );
    for day in costs["days"].as_array().unwrap() {
        let rows: Vec<&Value> = costs["project_days"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["day"] == day["day"])
            .collect();
        assert_rows_sum_to(&rows, day, &format!("project_days of {}", day["day"]));
    }
}

#[tokio::test]
async fn read_costs_refuses_a_period_cost_control_does_not_have() {
    let f = fixture().await;
    let token = f.person_token().await;
    f.refused(&token, "read_costs", json!({"period": "fortnight"}))
        .await;
    let missing = f.call(&token, "read_costs", json!({})).await;
    assert_eq!(missing["rpc_error"]["code"], -32602, "{missing}");
}

// --- Done when 4: how a run ended -------------------------------------------

#[tokio::test]
async fn read_run_gives_the_reason_a_run_failed() {
    let f = fixture().await;
    let token = f.person_token().await;
    let run = f
        .engine
        .start_run(f.tasks[1], Some(f.developer), None)
        .await
        .unwrap()
        .id;
    f.complete(
        run,
        json!({"status": "failed", "error": HOST_FAILURE, "stop_kind": "tools_unreachable"}),
    )
    .await;
    let read = f
        .ok(&token, "read_run", json!({"run": run.to_string()}))
        .await;
    assert_eq!(read["id"], run.to_string());
    assert_eq!(read["task"], "TSK-2");
    assert_eq!(read["agent"], "Developer");
    assert_eq!(read["status"], "failed");
    assert_eq!(read["reason"]["error"], HOST_FAILURE, "{read}");
    assert_eq!(read["reason"]["category"], "runner", "{read}");
}

/// Lumi's "why did this fail" repeats the decision model's reading of the
/// run, which `read_run` gives under `reason.reading`.
#[tokio::test]
async fn read_run_gives_the_decision_models_reading_of_a_failed_run() {
    let f = fixture().await;
    let token = f.person_token().await;
    let run = f
        .engine
        .start_run(f.tasks[1], Some(f.developer), None)
        .await
        .unwrap()
        .id;
    f.complete(run, json!({"status": "failed", "error": HOST_FAILURE}))
        .await;
    let quote = "CONFLICT (content): Merge conflict in Cargo.lock";
    sqlx::query("insert into run_readings (run_id, cause, quote, quote_from, action, model, probability, created_at) values (?, 'conflict', ?, 'setup_log', 'resume', 'typesafe/jev-1.14', 0.91, ?)")
        .bind(run)
        .bind(quote)
        .bind(Utc::now().to_rfc3339())
        .execute(&f.engine.db.pool)
        .await
        .unwrap();

    let read = f
        .ok(&token, "read_run", json!({"run": run.to_string()}))
        .await;

    assert_eq!(read["reason"]["error"], HOST_FAILURE, "{read}");
    assert_eq!(
        read["reason"]["reading"],
        json!({
            "cause": "conflict",
            "text": "A file was left in a version-control conflict.",
            "quote": quote,
            "quote_from": "setup_log",
            "action": "Resume the task to run the turn again.",
            "model": "typesafe/jev-1.14",
            "probability": 0.91,
        }),
        "{read}"
    );
}

/// With no reading, as with no decision model, `reading` is null and the
/// rest of the reason is as before.
#[tokio::test]
async fn read_run_gives_no_reading_when_the_model_made_none() {
    let f = fixture().await;
    let token = f.person_token().await;
    let run = f
        .engine
        .start_run(f.tasks[1], Some(f.developer), None)
        .await
        .unwrap()
        .id;
    f.complete(run, json!({"status": "failed", "error": HOST_FAILURE}))
        .await;

    let read = f
        .ok(&token, "read_run", json!({"run": run.to_string()}))
        .await;

    assert_eq!(read["reason"]["error"], HOST_FAILURE, "{read}");
    let reason = read["reason"].as_object().unwrap();
    assert!(reason.contains_key("reading"), "{read}");
    assert!(reason["reading"].is_null(), "{read}");
}

#[tokio::test]
async fn read_run_gives_the_reason_a_run_was_stopped() {
    let f = fixture().await;
    let token = f.person_token().await;
    f.ok(&token, "cancel_run", json!({"task": "TSK-1"})).await;
    let read = f
        .ok(&token, "read_run", json!({"run": f.live.to_string()}))
        .await;
    assert_eq!(read["status"], "cancelled", "{read}");
    assert_eq!(read["agent"], "Reviewer");
    assert_eq!(read["reason"]["error"], "cancelled by a human", "{read}");
}

#[tokio::test]
async fn read_run_gives_turns_tokens_and_cost_of_a_succeeded_run() {
    let f = fixture().await;
    let token = f.person_token().await;
    let read = f
        .ok(&token, "read_run", json!({"run": f.succeeded.to_string()}))
        .await;
    assert_eq!(read["status"], "succeeded");
    assert_eq!(read["task"], "TSK-1");
    assert_eq!(read["agent"], "Developer");
    assert_eq!(read["attempt"], 1);
    assert_eq!(read["summary"], "Built it.");
    assert!(read["reason"].is_null(), "{read}");
    assert!(read.as_object().unwrap().contains_key("reason"));
    assert_eq!(read["turns"], 7);
    assert_eq!(read["tool_calls"], 12);
    assert_eq!(
        read["tokens"],
        json!({"in": 1000, "out": 200, "cache_read": 300, "cache_write": 40})
    );
    assert_eq!(read["model"], "model-x-2026");
    assert_eq!(read["cost"]["api_equivalent_usd"], 0.5);
    assert_eq!(read["cost"]["actual_usd"], 0.0);
    assert_eq!(read["cost"]["source"], "estimated");
    assert_eq!(read["cost"]["estimated"], true);
    for field in ["started_at", "finished_at"] {
        assert!(read[field].is_string(), "{field}: {read}");
    }
}

#[tokio::test]
async fn read_run_marks_a_reported_cost_as_not_estimated() {
    let f = fixture().await;
    sqlx::query("update runs set cost_source = 'reported' where id = ?")
        .bind(f.succeeded)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let token = f.person_token().await;
    let read = f
        .ok(&token, "read_run", json!({"run": f.succeeded.to_string()}))
        .await;
    assert_eq!(read["cost"]["source"], "reported");
    assert_eq!(read["cost"]["estimated"], false);
    sqlx::query("update runs set cost_source = null where id = ?")
        .bind(f.succeeded)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let read = f
        .ok(&token, "read_run", json!({"run": f.succeeded.to_string()}))
        .await;
    assert!(read["cost"]["estimated"].is_null(), "{read}");
}

#[tokio::test]
async fn read_run_does_not_know_an_unknown_run() {
    let f = fixture().await;
    let token = f.person_token().await;
    let unknown = Uuid::now_v7();
    let refusal = f
        .refused(&token, "read_run", json!({"run": unknown.to_string()}))
        .await;
    assert!(
        refusal.contains(&format!("no such run: {unknown}")),
        "{refusal}"
    );
}

// --- Done when 5: nothing outside the caller's workspaces --------------------

#[tokio::test]
async fn a_non_member_cannot_change_a_task_elsewhere() {
    let f = fixture().await;
    let token = f.person_token().await;
    let before = f.record(f.foreign.task).await;
    for task in [json!(f.foreign.task.to_string()), json!("ELS-1")] {
        f.refused(
            &token,
            "update_task",
            json!({"task": task, "title": "Mine now"}),
        )
        .await;
        f.refused(
            &token,
            "set_milestone",
            json!({"task": task, "milestone": f.foreign.milestone.to_string()}),
        )
        .await;
        f.refused(
            &token,
            "set_milestone",
            json!({"task": task, "milestone": "none"}),
        )
        .await;
        f.refused(
            &token,
            "set_assignee",
            json!({"task": task, "assignee": f.foreign.agent.to_string()}),
        )
        .await;
        f.refused(
            &token,
            "set_assignee",
            json!({"task": task, "assignee": "none"}),
        )
        .await;
        f.refused(
            &token,
            "abandon_task",
            json!({"task": task, "reason": "Mine now."}),
        )
        .await;
    }
    assert_eq!(f.record(f.foreign.task).await, before);
}

#[tokio::test]
async fn a_non_member_cannot_read_a_workspace_elsewhere() {
    let f = fixture().await;
    let token = f.person_token().await;
    let w = f.foreign.workspace.to_string();
    f.refused(&token, "list_milestones", json!({"workspace": w}))
        .await;
    f.refused(&token, "list_agents", json!({"workspace": w}))
        .await;
    f.refused(
        &token,
        "read_costs",
        json!({"period": "7d", "workspace": w}),
    )
    .await;
    let run = f.foreign.run.to_string();
    let refusal = f.refused(&token, "read_run", json!({"run": run})).await;
    assert!(
        refusal.contains(&format!("no such run: {run}")),
        "{refusal}"
    );
    assert!(!refusal.contains("Hidden failure."), "{refusal}");
    // The caller's own lists never carry the other workspace's rows.
    let milestones = f.ok(&token, "list_milestones", json!({})).await.to_string();
    assert!(!milestones.contains("Hidden milestone"), "{milestones}");
    let agents = f.ok(&token, "list_agents", json!({})).await.to_string();
    assert!(!agents.contains("Stranger"), "{agents}");
}

#[tokio::test]
async fn a_milestone_or_agent_from_elsewhere_is_refused_on_ones_own_task() {
    let f = fixture().await;
    let token = f.person_token().await;
    let before = f.record(f.tasks[0]).await;
    f.refused(
        &token,
        "set_milestone",
        json!({"task": "TSK-1", "milestone": f.foreign.milestone.to_string()}),
    )
    .await;
    f.refused(
        &token,
        "set_assignee",
        json!({"task": "TSK-1", "assignee": f.foreign.agent.to_string()}),
    )
    .await;
    assert_eq!(f.record(f.tasks[0]).await, before);
}

// --- Done when 6: the contributor notes carry the rule ----------------------

#[test]
fn the_contributor_notes_carry_the_rule_about_new_actions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let agents = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    assert!(
        agents.contains("## Person tools"),
        "AGENTS.md has no Person tools section"
    );
    assert!(
        agents.contains("A new action in the app comes with its person tool"),
        "AGENTS.md does not carry the rule"
    );
    assert!(
        agents.contains("The tool calls what the app calls"),
        "AGENTS.md does not say the tool calls what the app calls"
    );
    let standards = fs::read_to_string(root.join("docs/CODE-STANDARDS.md")).unwrap();
    assert!(
        standards.contains("### Person tools follow the app"),
        "docs/CODE-STANDARDS.md has no Person tools subsection"
    );
}

/// Puts a task straight into `status`, as a run's handover would leave it.
async fn put_in(f: &Fixture, task: Uuid, status: &str) {
    sqlx::query("update issues set status = ? where id = ?")
        .bind(status)
        .bind(task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
}

async fn merged_at(f: &Fixture, task: Uuid) -> Option<String> {
    sqlx::query_scalar("select merged_at from issues where id = ?")
        .bind(task)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn move_task_to_done_records_the_finish_as_merge_does() {
    let f = fixture().await;
    let token = f.person_token().await;
    put_in(&f, f.tasks[2], "in_review").await;

    let moved = f
        .ok(
            &token,
            "move_task",
            json!({"task": "TSK-3", "status": "done"}),
        )
        .await;
    assert_eq!(moved["status"], "done", "{moved}");
    assert!(
        merged_at(&f, f.tasks[2]).await.is_some(),
        "a task moved to Done through the tool has no merged_at"
    );
}

#[tokio::test]
async fn move_task_to_done_is_refused_when_the_pull_request_cannot_be_read() {
    let f = fixture().await;
    let token = f.person_token().await;
    let repo = Uuid::now_v7();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'widgets','https://github.com/acme/widgets.git','1',?)")
        .bind(repo).bind(f.projects[0]).bind(Utc::now().to_rfc3339())
        .execute(&f.engine.db.pool).await.unwrap();
    sqlx::query("update issues set repo_id = ?, pr_number = 5, status = 'in_review' where id = ?")
        .bind(repo)
        .bind(f.tasks[3])
        .execute(&f.engine.db.pool)
        .await
        .unwrap();

    // No token and no GitHub App are stored: GitHub cannot be asked.
    let refused = f
        .refused(
            &token,
            "move_task",
            json!({"task": "TSK-4", "status": "done"}),
        )
        .await;
    assert!(
        refused.contains("GitHub could not be asked about pull request #5, so TSK-4 was not moved"),
        "{refused}"
    );
    let status: String = sqlx::query_scalar("select status from issues where id = ?")
        .bind(f.tasks[3])
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(status, "in_review");
    assert_eq!(merged_at(&f, f.tasks[3]).await, None);
}
