//! Acceptance tests for "A parent's runs and cost include its sub-tasks, with
//! a table per task" (see the task's plan, S5).
//!
//! The contract these tests fix:
//! - GraphQL `Issue.effort { total: IssueStats!, tasks: [{ issue, stats }] }`:
//!   the task itself first, then its sub-tasks in their order; `total` is the
//!   sum of the rows.
//! - GraphQL `Issue.subTaskRuns`: every run of the sub-tasks, newest first;
//!   `Issue.runs` and `Issue.stats` stay the task's own.
//! - Turns are `model_turns`, failed runs are `status = 'failed'`, tokens are
//!   in + out, cost is `api_equivalent_usd`, as the strip counts today.
//! - Person tool `read_effort(task)` gives the same numbers.
//! - Cost control counts every run once, whether or not its task is a sub-task.

use async_graphql::Request;
use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::tasks::NewIssue;
use hulahoop_server::{auth, gql};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-effort-tests";

const STATS: &str = "runs failedRuns turns toolCalls tokens apiEquivalentUsd activeMinutes";

/// The fields every row and the total are compared on.
const SUMMED: [&str; 6] = [
    "runs",
    "failedRuns",
    "turns",
    "toolCalls",
    "tokens",
    "apiEquivalentUsd",
];

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    shop: Uuid,
    agent: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// What one run took, as the runs table records it.
struct Took {
    status: &'static str,
    turns: i64,
    tool_calls: i64,
    tokens_in: i64,
    tokens_out: i64,
    usd: f64,
    /// Minutes before now the run was created; it finished ten minutes later.
    ago: i64,
}

const OK: Took = Took {
    status: "succeeded",
    turns: 3,
    tool_calls: 7,
    tokens_in: 1000,
    tokens_out: 200,
    usd: 0.5,
    ago: 60,
};

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-sub-task-effort-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let now = Utc::now();
    let shop = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Shop','SHP',?)",
    )
    .bind(shop)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    let agent = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','opencode-go/model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now)
        .execute(&db.pool).await.unwrap();
    let other = Uuid::now_v7();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?, 'Elsewhere', 'elsewhere', 'ELS', ?)")
        .bind(other).bind(now)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,'ELS-1',1,'Far away','backlog',?,?)")
        .bind(Uuid::now_v7()).bind(other).bind(now).bind(now)
        .execute(&db.pool).await.unwrap();
    let engine = Arc::new(Engine::new(db));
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
        shop,
        agent,
    }
}

impl Fixture {
    async fn file(&self, title: &str) -> (Uuid, String) {
        let issue = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                title: title.into(),
                ..NewIssue::default()
            })
            .await
            .unwrap();
        (issue.id, issue.issue_key)
    }

    /// A finished run on `task`; its id.
    async fn run(&self, task: Uuid, took: Took) -> Uuid {
        let id = Uuid::now_v7();
        let created = Utc::now() - Duration::minutes(took.ago);
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at, finished_at, model_turns, tool_calls, tokens_in, tokens_out, api_equivalent_usd) values (?,?,null,?,1,'main','prompt','/tmp',?,'model-x',?,?,?,?,?,?,?,?)")
            .bind(id).bind(task).bind(self.agent).bind(took.status)
            .bind(created).bind(created).bind(created + Duration::minutes(10))
            .bind(took.turns).bind(took.tool_calls).bind(took.tokens_in).bind(took.tokens_out).bind(took.usd)
            .execute(&self.engine.db.pool).await.unwrap();
        id
    }

    async fn gql(&self, query: String) -> Value {
        let owner = self.engine.db.local_user_id().await.unwrap();
        let request = Request::new(query.clone()).data(CurrentUser { id: owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        if let Some(e) = response.errors.first() {
            panic!("{query} failed: {}", e.message);
        }
        response.data.into_json().unwrap()
    }

    async fn link(&self, parent: Uuid, child: Uuid) {
        self.gql(format!(
            r#"mutation {{ linkSubTask(parentId: "{parent}", issueId: "{child}") {{ issue {{ key }} }} }}"#
        ))
        .await;
    }

    async fn reorder(&self, parent: Uuid, order: &[Uuid]) {
        let ids: Vec<String> = order.iter().map(|id| format!("\"{id}\"")).collect();
        self.gql(format!(
            r#"mutation {{ reorderSubTasks(parentId: "{parent}", issueIds: [{}]) {{ key }} }}"#,
            ids.join(", ")
        ))
        .await;
    }

    /// The task's `stats`, `effort`, `runs` and `subTaskRuns`.
    async fn effort(&self, task: Uuid) -> Value {
        let data = self
            .gql(format!(
                r#"{{ issue(id: "{task}") {{ stats {{ {STATS} }}
                    effort {{ total {{ {STATS} }} tasks {{ issue {{ id key title status }} stats {{ {STATS} }} }} }}
                    runs {{ id issueId }} subTaskRuns {{ id issueId }} }} }}"#
            ))
            .await;
        data["issue"].clone()
    }

    async fn cost_report(&self) -> Value {
        let workspace = self.workspace;
        self.gql(format!(
            r#"query {{ costReport(workspaceId: "{workspace}", period: "7d") }}"#
        ))
        .await["costReport"]
            .clone()
    }

    async fn person_token(&self) -> String {
        let owner = self.engine.db.local_user_id().await.unwrap();
        auth::create_api_token(&self.engine.db, owner, "mcp")
            .await
            .unwrap()
            .1
    }

    /// `tools/call`: `Ok(json of the text block)` or `Err(the refusal's text)`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Result<Value, String> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": tool, "arguments": arguments}});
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
        let body: Value = res.json().await.unwrap();
        if body["error"].is_object() {
            return Err(body["error"]["message"].as_str().unwrap_or_default().into());
        }
        let result = &body["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        if result["isError"] == true {
            return Err(text.into());
        }
        serde_json::from_str(text).map_err(|_| format!("{tool}: not JSON: {text}"))
    }
}

fn row_keys(effort: &Value) -> Vec<String> {
    effort["tasks"]
        .as_array()
        .unwrap_or_else(|| panic!("no effort.tasks: {effort}"))
        .iter()
        .map(|row| row["issue"]["key"].as_str().unwrap().to_string())
        .collect()
}

fn ids(runs: &Value) -> Vec<String> {
    runs.as_array()
        .unwrap_or_else(|| panic!("not a list: {runs}"))
        .iter()
        .map(|run| run["id"].as_str().unwrap().to_string())
        .collect()
}

/// A parent with one run of its own; sub-task A with two runs, one failed;
/// sub-task B with none. Returns (parent, a, b) with their keys.
async fn parent_with_two_sub_tasks(f: &Fixture) -> [(Uuid, String); 3] {
    let parent = f.file("Checkout").await;
    let a = f.file("Basket").await;
    let b = f.file("Payment").await;
    f.link(parent.0, a.0).await;
    f.link(parent.0, b.0).await;
    f.run(
        parent.0,
        Took {
            turns: 2,
            tool_calls: 5,
            tokens_in: 100,
            tokens_out: 20,
            usd: 0.25,
            ago: 90,
            ..OK
        },
    )
    .await;
    f.run(a.0, Took { ago: 80, ..OK }).await;
    f.run(
        a.0,
        Took {
            status: "failed",
            turns: 1,
            tool_calls: 2,
            tokens_in: 10,
            tokens_out: 5,
            usd: 0.125,
            ago: 70,
        },
    )
    .await;
    [parent, a, b]
}

// --- Done when 2 and 4: the rows and their total --------------------------------------

#[tokio::test]
async fn a_parents_effort_is_its_own_row_then_its_sub_tasks_and_the_total_is_their_sum() {
    let f = fixture().await;
    let [(parent, pk), (_, ak), (_, bk)] = parent_with_two_sub_tasks(&f).await;

    let issue = f.effort(parent).await;
    let effort = &issue["effort"];
    assert_eq!(row_keys(effort), vec![pk, ak, bk], "{effort}");

    let rows = effort["tasks"].as_array().unwrap();
    assert_eq!(
        rows[0]["stats"], issue["stats"],
        "the task's own row is its stats"
    );
    assert_eq!(issue["stats"]["runs"], 1, "stats stay the task's own");

    let a = &rows[1]["stats"];
    assert_eq!(a["runs"], 2, "{a}");
    assert_eq!(a["failedRuns"], 1, "{a}");
    assert_eq!(a["turns"], 4, "turns are the runs' model turns: {a}");
    assert_eq!(a["tokens"], 1215, "tokens are in + out: {a}");

    let b = &rows[2]["stats"];
    for field in SUMMED {
        assert_eq!(
            b[field].as_f64(),
            Some(0.0),
            "{field} of a task with no runs: {b}"
        );
    }

    let total = &effort["total"];
    for field in SUMMED {
        let sum: f64 = rows
            .iter()
            .map(|row| row["stats"][field].as_f64().unwrap())
            .sum();
        assert_eq!(total[field].as_f64(), Some(sum), "total {field}: {effort}");
    }
    assert_eq!(total["runs"], 3, "{total}");
    assert_eq!(total["failedRuns"], 1, "{total}");
    assert_eq!(total["turns"], 6, "{total}");
    assert_eq!(total["toolCalls"], 14, "{total}");
    assert_eq!(total["tokens"], 1335, "{total}");
    assert_eq!(total["apiEquivalentUsd"], 0.875, "{total}");
}

#[tokio::test]
async fn the_rows_follow_the_sub_tasks_order_after_a_reorder() {
    let f = fixture().await;
    let [(parent, pk), (a, ak), (b, bk)] = parent_with_two_sub_tasks(&f).await;

    f.reorder(parent, &[b, a]).await;

    let effort = &f.effort(parent).await["effort"];
    assert_eq!(row_keys(effort), vec![pk, bk, ak], "{effort}");
    assert_eq!(effort["tasks"][2]["stats"]["runs"], 2, "{effort}");
}

// --- Done when 5: the run list ---------------------------------------------------------

#[tokio::test]
async fn sub_task_runs_hold_every_sub_tasks_runs_newest_first_and_runs_stay_the_tasks_own() {
    let f = fixture().await;
    let parent = f.file("Checkout").await.0;
    let a = f.file("Basket").await.0;
    let b = f.file("Payment").await.0;
    f.link(parent, a).await;
    f.link(parent, b).await;
    let own = f.run(parent, Took { ago: 50, ..OK }).await;
    let a_old = f.run(a, Took { ago: 40, ..OK }).await;
    let b_mid = f.run(b, Took { ago: 30, ..OK }).await;
    let a_new = f.run(a, Took { ago: 20, ..OK }).await;

    let issue = f.effort(parent).await;
    assert_eq!(ids(&issue["runs"]), vec![own.to_string()], "{issue}");
    assert_eq!(
        ids(&issue["subTaskRuns"]),
        vec![a_new.to_string(), b_mid.to_string(), a_old.to_string()],
        "{issue}"
    );
    let owners: Vec<&Value> = issue["subTaskRuns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| &run["issueId"])
        .collect();
    assert_eq!(
        owners,
        vec![
            &json!(a.to_string()),
            &json!(b.to_string()),
            &json!(a.to_string())
        ],
        "each run carries its sub-task: {issue}"
    );
}

// --- Done when 1: a task with no sub-tasks ---------------------------------------------

#[tokio::test]
async fn a_task_without_sub_tasks_has_one_row_equal_to_its_stats_and_no_sub_task_runs() {
    let f = fixture().await;
    let (task, key) = f.file("Alone").await;
    f.run(task, OK).await;

    let issue = f.effort(task).await;
    let effort = &issue["effort"];
    assert_eq!(row_keys(effort), vec![key], "{effort}");
    assert_eq!(effort["tasks"][0]["stats"], issue["stats"], "{effort}");
    for field in SUMMED {
        assert_eq!(
            effort["total"][field], issue["stats"][field],
            "{field}: {issue}"
        );
    }
    assert_eq!(issue["subTaskRuns"], json!([]), "{issue}");
}

// --- Done when 6: cost control ---------------------------------------------------------

#[tokio::test]
async fn cost_control_counts_the_same_before_and_after_tasks_become_sub_tasks() {
    let f = fixture().await;
    let parent = f.file("Checkout").await.0;
    let a = f.file("Basket").await.0;
    let b = f.file("Payment").await.0;
    f.run(parent, OK).await;
    f.run(a, Took { usd: 0.25, ..OK }).await;
    f.run(
        a,
        Took {
            status: "failed",
            usd: 0.125,
            ..OK
        },
    )
    .await;
    f.run(b, OK).await;

    let before = f.cost_report().await;
    f.link(parent, a).await;
    f.link(parent, b).await;
    // The parent's effort is read, so a roll-up has been computed.
    f.effort(parent).await;
    let after = f.cost_report().await;

    assert_eq!(after["current"]["runs"], 4, "every run once: {after}");
    for part in ["current", "previous", "tasks", "projects"] {
        assert_eq!(before[part], after[part], "cost report {part} changed");
    }
    assert_eq!(
        after["current"]["equivalentUsd"], 1.375,
        "{}",
        after["current"]
    );
}

// --- The person tool ---------------------------------------------------------------------

#[tokio::test]
async fn read_effort_gives_the_same_numbers_as_the_app() {
    let f = fixture().await;
    let [(parent, pk), (_, ak), (_, bk)] = parent_with_two_sub_tasks(&f).await;
    let effort = f.effort(parent).await["effort"].clone();
    let token = f.person_token().await;

    let read = f
        .call(&token, "read_effort", json!({"task": pk}))
        .await
        .unwrap_or_else(|refusal| panic!("read_effort was refused: {refusal}"));

    assert_eq!(read["key"], json!(pk), "{read}");
    assert_eq!(read["basis"], "api_rates", "{read}");
    let keys: Vec<&str> = read["tasks"]
        .as_array()
        .unwrap_or_else(|| panic!("no tasks: {read}"))
        .iter()
        .map(|row| row["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec![pk.as_str(), ak.as_str(), bk.as_str()], "{read}");
    assert_eq!(read["tasks"][0]["this_task"], true, "{read}");
    assert_eq!(read["tasks"][1]["this_task"], false, "{read}");
    assert_eq!(read["tasks"][1]["title"], "Basket", "{read}");
    assert!(read["tasks"][1]["status"].is_string(), "{read}");

    let pairs = [
        ("runs", "runs"),
        ("failed_runs", "failedRuns"),
        ("turns", "turns"),
        ("tool_calls", "toolCalls"),
        ("tokens", "tokens"),
        ("cost_usd", "apiEquivalentUsd"),
    ];
    for (tool, app) in pairs {
        assert_eq!(
            read["total"][tool].as_f64(),
            effort["total"][app].as_f64(),
            "total {tool}: {read}"
        );
        for (i, row) in effort["tasks"].as_array().unwrap().iter().enumerate() {
            assert_eq!(
                read["tasks"][i][tool].as_f64(),
                row["stats"][app].as_f64(),
                "row {i} {tool}: {read}"
            );
        }
    }
}

#[tokio::test]
async fn read_effort_refuses_a_task_elsewhere_as_list_runs_does() {
    let f = fixture().await;
    let token = f.person_token().await;
    let task = json!({"task": "ELS-1"});

    let listed = f.call(&token, "list_runs", task.clone()).await;
    let read = f.call(&token, "read_effort", task).await;

    let listed = listed.expect_err("list_runs reads a task elsewhere");
    let read = read.expect_err("read_effort reads a task elsewhere");
    assert_eq!(read, listed);
}
