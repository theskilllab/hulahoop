//! Acceptance tests for "Unplanned or Ready": a task in Backlog carries a
//! person's marker, `issues.ready`, false until a person sets it with
//! `setIssueReady` or the `mark_task` person tool. Only a task in Backlog is
//! marked; the marker is kept for good; `list_tasks` filters by it; nothing
//! that starts work reads it.
//!
//! The routine caller's refusal and its move to To do need `Origin::Routine`,
//! which only the crate's own tests can make: see `src/mcp/tests/marker.rs`.
//! The run token's refusal is in `tests/mcp.rs`.

use async_graphql::Request;
use chrono::{Duration, Utc};
use hulahoop_core::contract;
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::{self, CurrentUser};
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use hulahoop_server::services::task_proposals::NewTaskProposal;
use hulahoop_server::services::TaskProposalService;
use serde_json::{json, Value};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-the-ready-marker";
const LUMI_MODEL: &str = "opencode-go/model-x";

/// Backlog and To do both ways, every column a person's, so a move starts
/// nothing.
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: Backlog\n\nNext: In progress\n\n## In progress\n\nUsers: human\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// The refusal for a task outside Backlog (the plan's D3), status as
/// `IssueStatus::title` writes it.
const NOT_IN_BACKLOG: &str = "TSK-2 is To do; only a task in Backlog is marked Ready or Unplanned.";

/// The migration that adds the marker.
const READY_MARKER: i64 = 72;

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    /// TSK-1, in progress, with a finished Developer run.
    active: Uuid,
    /// The Developer's run on TSK-1 and its agent.
    run: (Uuid, Uuid),
    /// TSK-2, in Backlog.
    task: Uuid,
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

async fn seed_task(db: &Db, workspace: Uuid, project: Uuid, number: i64, status: &str) -> Uuid {
    let id = Uuid::now_v7();
    let then = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,null,?,?,?,'The body.',?,?,?)")
        .bind(id).bind(workspace).bind(project).bind(format!("TSK-{number}")).bind(number)
        .bind(format!("Task {number}")).bind(status).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    id
}

async fn seed_run(db: &Db, workspace: Uuid, task: Uuid, dir: &Path) -> (Uuid, Uuid) {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    let then = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi',?,?,?)")
        .bind(agent).bind(workspace).bind(LUMI_MODEL).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, finished_at) values (?,?,null,?,1,'main','prompt',?,'succeeded','model-x',?,?)")
        .bind(run).bind(task).bind(agent).bind(dir.join("runs/dev").to_string_lossy().to_string())
        .bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    (run, agent)
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-ready-marker-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner: Uuid = sqlx::query_scalar("select user_id from workspace_members limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let project = seed_project(&db, workspace).await;
    let active = seed_task(&db, workspace, project, 1, "in_progress").await;
    let task = seed_task(&db, workspace, project, 2, "backlog").await;
    let run = seed_run(&db, workspace, active, &dir).await;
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
        base,
        engine,
        http: reqwest::Client::new(),
        dir,
        workspace,
        owner,
        active,
        run,
        task,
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

    async fn gql_ok(&self, query: &str) -> Value {
        self.gql(query)
            .await
            .unwrap_or_else(|error| panic!("{query}: {error}"))
    }

    /// `Issue.ready` as GraphQL reads it.
    async fn ready(&self, task: Uuid) -> bool {
        let data = self
            .gql_ok(&format!(r#"{{ issue(id: "{task}") {{ ready }} }}"#))
            .await;
        data["issue"]["ready"]
            .as_bool()
            .unwrap_or_else(|| panic!("Issue.ready is a Boolean: {data}"))
    }

    async fn set_issue_ready(&self, task: Uuid, ready: bool) -> Result<Value, String> {
        self.gql(&format!(
            r#"mutation {{ setIssueReady(issueId: "{task}", ready: {ready}) {{ id ready }} }}"#
        ))
        .await
    }

    async fn marker_used(&self) -> bool {
        let data = self
            .gql_ok(&format!(
                r#"{{ readyMarkerUsed(workspaceId: "{}") }}"#,
                self.workspace
            ))
            .await;
        data["readyMarkerUsed"].as_bool().unwrap()
    }

    async fn put(&self, task: Uuid, status: &str) {
        sqlx::query("update issues set status = ? where id = ?")
            .bind(status)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn id_of(&self, key: &str) -> Uuid {
        sqlx::query_scalar("select id from issues where issue_key = ?")
            .bind(key)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn person_token(&self) -> String {
        auth::create_api_token(&self.engine.db, self.owner, "mcp")
            .await
            .unwrap()
            .1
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

    /// A Lumi conversation's token: ask, then claim the job as the runner does.
    async fn lumi_token(&self) -> String {
        let ask = format!(
            r#"mutation {{ askLumi(workspaceId: "{}", text: "Mark it ready, please.") {{ id }} }}"#,
            self.workspace
        );
        self.gql_ok(&ask).await;
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        envelope["spec"]["mcp_token"]
            .as_str()
            .unwrap_or_else(|| panic!("no Lumi token: {envelope}"))
            .to_string()
    }

    /// `tools/call`'s result, or `{"rpc_error": ..}`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": tool, "arguments": arguments}});
        let (status, body) = self.post("/mcp", bearer, body).await;
        assert_eq!(status, 200, "{tool}: {body}");
        if body["error"].is_object() {
            return json!({"rpc_error": body["error"]});
        }
        body["result"].clone()
    }

    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], false, "{tool} {arguments}: {result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    /// A refused call's sentence; never "there is no tool named", so it cannot
    /// pass before the tool exists.
    async fn refused(&self, bearer: &str, tool: &str, arguments: Value) -> String {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert!(result["rpc_error"].is_null(), "{tool}: {result}");
        assert_eq!(result["isError"], true, "{tool} {arguments}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap().to_string();
        assert!(!text.contains("there is no tool named"), "{text}");
        text
    }

    /// The keys `list_tasks` returns for `arguments`, sorted.
    async fn listed(&self, bearer: &str, arguments: Value) -> Vec<String> {
        let listed = self.ok(bearer, "list_tasks", arguments).await;
        let mut keys: Vec<String> = listed["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|task| task["key"].as_str().unwrap().to_string())
            .collect();
        keys.sort();
        keys
    }

    /// The task `list_tasks` (no filter) lists under `key`.
    async fn listed_task(&self, bearer: &str, key: &str) -> Value {
        let listed = self.ok(bearer, "list_tasks", json!({})).await;
        listed["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["key"] == key)
            .cloned()
            .unwrap_or_else(|| panic!("{key} is not listed: {listed}"))
    }
}

// --- Done when 1: every new task is Unplanned --------------------------------

#[tokio::test]
async fn every_way_of_making_a_task_makes_it_unplanned() {
    let f = fixture().await;
    let person = f.person_token().await;
    let mut made = Vec::new();

    let created = f
        .gql_ok(&format!(
            r#"mutation {{ createIssue(workspaceId: "{}", title: "From the app", body: "") {{ id ready }} }}"#,
            f.workspace
        ))
        .await;
    assert_eq!(created["createIssue"]["ready"], false, "createIssue");
    made.push((
        "createIssue",
        Uuid::parse_str(created["createIssue"]["id"].as_str().unwrap()).unwrap(),
    ));

    let by_person = f
        .ok(&person, "create_task", json!({"title": "From a person"}))
        .await;
    made.push((
        "create_task, person",
        f.id_of(by_person["key"].as_str().unwrap()).await,
    ));

    let sub = f
        .ok(
            &person,
            "create_sub_task",
            json!({"task": "TSK-2", "title": "A part of it"}),
        )
        .await;
    made.push((
        "create_sub_task",
        f.id_of(sub["key"].as_str().unwrap()).await,
    ));

    let proposal = TaskProposalService::new(&f.engine.db)
        .create(NewTaskProposal {
            workspace_id: f.workspace,
            project_id: None,
            issue_id: f.active,
            run_id: f.run.0,
            agent_id: f.run.1,
            title: "From a proposal",
            body: "Seen on the way.",
            reason: "outside this task",
        })
        .await
        .unwrap();
    let accepted = f
        .ok(
            &person,
            "accept_proposal",
            json!({"proposal": proposal.id.to_string()}),
        )
        .await;
    made.push((
        "accept_proposal",
        f.id_of(accepted["task"]["key"].as_str().unwrap()).await,
    ));

    let lumi = f.lumi_token().await;
    let by_lumi = f
        .ok(&lumi, "create_task", json!({"title": "From Lumi"}))
        .await;
    made.push((
        "create_task, Lumi",
        f.id_of(by_lumi["key"].as_str().unwrap()).await,
    ));

    for (how, task) in made {
        assert!(!f.ready(task).await, "{how} makes an Unplanned task");
    }
}

// --- Done when 2: mark it, back, and refuse outside Backlog ------------------

#[tokio::test]
async fn mark_task_sets_a_backlog_task_ready_and_back() {
    let f = fixture().await;
    let person = f.person_token().await;
    let marked = f
        .ok(
            &person,
            "mark_task",
            json!({"task": "TSK-2", "as": "ready"}),
        )
        .await;
    assert_eq!(marked, json!({"key": "TSK-2", "ready": true}));
    assert!(f.ready(f.task).await);
    let again = f
        .ok(
            &person,
            "mark_task",
            json!({"task": "TSK-2", "as": "ready"}),
        )
        .await;
    assert_eq!(again["ready"], true, "marking the state it has succeeds");
    let unmarked = f
        .ok(
            &person,
            "mark_task",
            json!({"task": "TSK-2", "as": "unplanned"}),
        )
        .await;
    assert_eq!(unmarked, json!({"key": "TSK-2", "ready": false}));
    assert!(!f.ready(f.task).await);
}

#[tokio::test]
async fn set_issue_ready_sets_a_backlog_task_ready_and_back() {
    let f = fixture().await;
    let set = f.set_issue_ready(f.task, true).await.unwrap();
    assert_eq!(set["setIssueReady"]["ready"], true);
    assert!(f.ready(f.task).await);
    let again = f.set_issue_ready(f.task, true).await.unwrap();
    assert_eq!(
        again["setIssueReady"]["ready"], true,
        "the state it has succeeds"
    );
    let unset = f.set_issue_ready(f.task, false).await.unwrap();
    assert_eq!(unset["setIssueReady"]["ready"], false);
    assert!(!f.ready(f.task).await);
}

#[tokio::test]
async fn both_refuse_a_task_outside_backlog_with_the_same_sentence() {
    let f = fixture().await;
    let person = f.person_token().await;
    f.put(f.task, "todo").await;
    let by_tool = f
        .refused(
            &person,
            "mark_task",
            json!({"task": "TSK-2", "as": "ready"}),
        )
        .await;
    assert_eq!(by_tool, NOT_IN_BACKLOG);
    let by_app = f.set_issue_ready(f.task, true).await.unwrap_err();
    assert_eq!(by_app, NOT_IN_BACKLOG);
    assert!(!f.ready(f.task).await, "nothing was marked");
}

// --- Done when 3: kept for good, shown in Backlog only -----------------------

#[tokio::test]
async fn a_ready_task_that_leaves_backlog_and_returns_is_still_ready() {
    let f = fixture().await;
    let person = f.person_token().await;
    f.ok(
        &person,
        "mark_task",
        json!({"task": "TSK-2", "as": "ready"}),
    )
    .await;
    assert_eq!(f.listed_task(&person, "TSK-2").await["ready"], true);
    let read = f.ok(&person, "read_task", json!({"task": "TSK-2"})).await;
    assert_eq!(read["ready"], true, "{read}");

    f.ok(
        &person,
        "move_task",
        json!({"task": "TSK-2", "status": "todo"}),
    )
    .await;
    let listed = f.listed_task(&person, "TSK-2").await;
    assert!(listed.get("ready").is_none(), "only in Backlog: {listed}");
    let read = f.ok(&person, "read_task", json!({"task": "TSK-2"})).await;
    assert!(read.get("ready").is_none(), "only in Backlog: {read}");

    f.ok(
        &person,
        "move_task",
        json!({"task": "TSK-2", "status": "backlog"}),
    )
    .await;
    assert!(f.ready(f.task).await, "kept for good");
    assert_eq!(f.listed_task(&person, "TSK-2").await["ready"], true);
    let read = f.ok(&person, "read_task", json!({"task": "TSK-2"})).await;
    assert_eq!(read["ready"], true, "{read}");
}

// --- Done when 4: list_tasks filters Backlog by the marker -------------------

#[tokio::test]
async fn list_tasks_with_ready_returns_only_backlog_tasks_in_that_state() {
    let f = fixture().await;
    let person = f.person_token().await;
    let project = sqlx::query_scalar::<_, Uuid>("select project_id from issues where id = ?")
        .bind(f.task)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    let ready = seed_task(&f.engine.db, f.workspace, project, 3, "backlog").await;
    let started = seed_task(&f.engine.db, f.workspace, project, 4, "backlog").await;
    f.set_issue_ready(ready, true).await.unwrap();
    f.set_issue_ready(started, true).await.unwrap();
    f.put(started, "in_progress").await;

    assert_eq!(f.listed(&person, json!({"ready": true})).await, ["TSK-3"]);
    assert_eq!(f.listed(&person, json!({"ready": false})).await, ["TSK-2"]);
    assert_eq!(
        f.listed(&person, json!({})).await,
        ["TSK-1", "TSK-2", "TSK-3", "TSK-4"]
    );
    assert!(
        f.listed(&person, json!({"ready": true, "status": "todo"}))
            .await
            .is_empty(),
        "the filters combine"
    );
}

// --- Done when 5: Lumi marks a task when asked -------------------------------

#[tokio::test]
async fn lumi_in_a_conversation_marks_a_task_for_the_person() {
    let f = fixture().await;
    let lumi = f.lumi_token().await;
    let marked = f
        .ok(&lumi, "mark_task", json!({"task": "TSK-2", "as": "ready"}))
        .await;
    assert_eq!(marked, json!({"key": "TSK-2", "ready": true}));
    assert!(f.ready(f.task).await);

    let (caller, user): (String, Option<Uuid>) = sqlx::query_as(
        "select caller, user_id from mcp_calls where tool = 'mark_task' order by created_at desc limit 1",
    )
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!((caller.as_str(), user), ("lumi", Some(f.owner)));

    let data = f
        .gql_ok(&format!(
            r#"{{ issue(id: "{}") {{ lumiActions {{ state text undo }} }} }}"#,
            f.task
        ))
        .await;
    let actions = data["issue"]["lumiActions"].as_array().unwrap();
    assert_eq!(
        actions,
        &[json!({"state": "done", "text": "Marked TSK-2 as ready", "undo": "none"})],
        "listed with no Undo and not as something that cannot be undone"
    );
}

// --- Done when 7: Unplanned starts like any task -----------------------------

#[tokio::test]
async fn an_unplanned_task_moves_to_to_do_by_a_person_and_by_lumi() {
    let f = fixture().await;
    let person = f.person_token().await;
    let project = sqlx::query_scalar::<_, Uuid>("select project_id from issues where id = ?")
        .bind(f.task)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    let other = seed_task(&f.engine.db, f.workspace, project, 3, "backlog").await;
    assert!(!f.ready(f.task).await && !f.ready(other).await);
    let moved = f
        .ok(
            &person,
            "move_task",
            json!({"task": "TSK-2", "status": "todo"}),
        )
        .await;
    assert_eq!(moved["status"], "todo");
    let lumi = f.lumi_token().await;
    let moved = f
        .ok(
            &lumi,
            "move_task",
            json!({"task": "TSK-3", "status": "todo"}),
        )
        .await;
    assert_eq!(moved["status"], "todo");
}

// --- Done when 8: an upgraded database is all Unplanned ----------------------

/// A database migrated up to, not including, `version`, as an older binary
/// left it.
async fn database_before(dir: &Path, version: i64) -> sqlx::SqlitePool {
    fs::create_dir_all(dir).unwrap();
    let file = contract::database_file(dir);
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .unwrap()
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let before = Migrator {
        migrations: Cow::Owned(
            full.iter()
                .filter(|migration| migration.version < version)
                .cloned()
                .collect(),
        ),
        ..full
    };
    before.run(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn a_database_from_before_the_marker_opens_with_every_task_unplanned() {
    let dir = env::temp_dir().join(format!("hulahoop-ready-upgrade-{}", Uuid::now_v7()));
    let pool = database_before(&dir, READY_MARKER).await;
    let workspace = Uuid::now_v7();
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?,'Old','old','OLD',?)")
        .bind(workspace).bind(&now)
        .execute(&pool).await.unwrap();
    let statuses = ["backlog", "backlog", "todo", "in_progress", "done"];
    for (i, status) in statuses.iter().enumerate() {
        let number = i as i64 + 1;
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,null,null,?,?,'Old task','',?,?,?)")
            .bind(Uuid::now_v7()).bind(workspace).bind(format!("OLD-{number}")).bind(number)
            .bind(status).bind(&now).bind(&now)
            .execute(&pool).await.unwrap();
    }
    pool.close().await;

    let db = Db::open(&dir).await.unwrap();
    let rows: Vec<(String, bool)> =
        sqlx::query_as("select issue_key, ready from issues where workspace_id = ?")
            .bind(workspace)
            .fetch_all(&db.pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), statuses.len());
    for (key, ready) in rows {
        assert!(!ready, "{key} is Unplanned after the upgrade");
    }
    drop(db);
    let _ = fs::remove_dir_all(&dir);
}

// --- Done when 9: editing leaves the marker ----------------------------------

#[tokio::test]
async fn editing_a_ready_task_leaves_it_ready() {
    let f = fixture().await;
    let person = f.person_token().await;
    f.set_issue_ready(f.task, true).await.unwrap();
    f.ok(
        &person,
        "update_task",
        json!({"task": "TSK-2", "title": "A clearer title"}),
    )
    .await;
    assert!(f.ready(f.task).await, "update_task leaves it Ready");
    f.gql_ok(&format!(
        r#"mutation {{ updateIssue(id: "{}", body: "A clearer body.") {{ id }} }}"#,
        f.task
    ))
    .await;
    assert!(f.ready(f.task).await, "updateIssue leaves it Ready");
}

// --- Done when 10: whether the workspace has used the marker -----------------

#[tokio::test]
async fn ready_marker_used_follows_the_tasks_marked_in_any_status() {
    let f = fixture().await;
    assert!(!f.marker_used().await, "a fresh workspace");
    f.set_issue_ready(f.task, true).await.unwrap();
    assert!(f.marker_used().await, "once a task is marked");
    f.gql_ok(&format!(
        r#"mutation {{ moveIssue(issueId: "{}", status: "todo") {{ id }} }}"#,
        f.task
    ))
    .await;
    assert!(f.marker_used().await, "the marked task left Backlog");
    f.gql_ok(&format!(
        r#"mutation {{ moveIssue(issueId: "{}", status: "backlog") {{ id }} }}"#,
        f.task
    ))
    .await;
    f.set_issue_ready(f.task, false).await.unwrap();
    assert!(!f.marker_used().await, "marked Unplanned again");
}
