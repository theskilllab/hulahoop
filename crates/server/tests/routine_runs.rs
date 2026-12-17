//! Acceptance tests for running a routine now and reading its run history,
//! through the person tools (`/mcp`) and the app's GraphQL. Both doors call
//! `Engine::run_routine_now`, so they fire, refuse and answer alike.
//!
//! What these tests fix (the task's tests 1 to 5):
//! - `run_routine` and `runRoutineNow` fire an active or a stopped routine and
//!   leave its next run where it is; both are refused while a firing runs.
//! - `read_routine.runs` (newest 20), `list_routines[].last_run`,
//!   `Routine.runs(limit)` and `Routine.lastRun` tell the same firings,
//!   newest first.
//! - `run_routine` is asked-only: a firing's Lumi is refused it, a
//!   conversation's Lumi runs it and its reply lists the action.
//! - A non-member gets `no such routine` through both doors.
//!
//! The clock is `Engine::fire_due_routines(now)`; jobs are claimed and
//! completed the way the runner does.

use async_graphql::Request;
use chrono::{DateTime, Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::{self, CurrentUser};
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use hulahoop_server::routines::routine::{NewRoutine, Routine, RoutineFiring};
use hulahoop_server::services::{RoutineFiringService, RoutineService};
use serde_json::{json, Value};
use sqlx::AssertSqlSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-routine-runs";
const LUMI_MODEL: &str = "opencode-go/model-x";
const ASKED_ONLY: &str = "Lumi does this only when a person asks for it in the conversation.";
const BUSY: &str = "Daily recap is still running; wait for it to finish";
const STILL_RUNNING: &str = "the previous firing was still running";
const FAILED: &str = "the model refused the key";

/// The keys of a firing as the tools tell it.
const FIRING_KEYS: [&str; 7] = [
    "due_at",
    "finished_at",
    "id",
    "reason",
    "started_at",
    "status",
    "trigger",
];

/// The fields of a `RoutineFiring` the tests read.
const FIRING_FIELDS: &str = "id trigger status reason dueAt startedAt finishedAt messageId";

/// "Local" with its owner Rosa Park, a member Amy, a project with a
/// repository, and Lumi's harness set. Noor is an outsider: an owner of
/// "Garden club" only, so the tools resolve her own workspace and the
/// routine, not her membership of Local, decides the answer.
struct Fixture {
    engine: Arc<Engine>,
    http: reqwest::Client,
    base: String,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    member: Uuid,
    outsider: Uuid,
    garden: Uuid,
}

/// A `lumi` job the runner claimed.
struct Job {
    id: Uuid,
    token: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn exec(db: &Db, sql: &str, binds: &[Uuid]) {
    let mut query = sqlx::query(AssertSqlSafe(sql));
    for bind in binds {
        query = query.bind(bind);
    }
    query.execute(&db.pool).await.unwrap();
}

/// When the seeded rows were made: before any test's clock.
const THEN: &str = "'2026-12-01T00:00:00+00:00'";

/// The project, Amy (a member of Local) and Noor (a member of `garden`).
async fn seed(db: &Db, workspace: Uuid, garden: Uuid) -> (Uuid, Uuid) {
    let (project, repo, amy, noor) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let rows = [
        ("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Alpha','TSK',THEN)", vec![project, workspace]),
        ("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'alpha','/tmp/repo','1',THEN)", vec![repo, project]),
        ("insert into users (id, name, email, created_at) values (?, 'Amy', 'amy@example.test', THEN)", vec![amy]),
        ("insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')", vec![workspace, amy]),
        ("insert into users (id, name, email, created_at) values (?, 'Noor', 'noor@example.test', THEN)", vec![noor]),
        ("insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'owner')", vec![garden, noor]),
    ];
    for (sql, binds) in rows {
        exec(db, &sql.replace("THEN", THEN), &binds).await;
    }
    (amy, noor)
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-routine-runs-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let rename = "update users set name = 'Rosa Park' where id = ?";
    exec(&db, rename, &[owner]).await;
    let engine = Arc::new(Engine::new(db));
    let garden = engine
        .create_workspace("Garden club", Some("GC"), None)
        .await;
    let garden = garden.unwrap().id;
    let (member, outsider) = seed(&engine.db, workspace, garden).await;
    engine.set_agent_key("opencode-go", "k").await.unwrap();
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
        member,
        outsider,
        garden,
    }
}

impl Fixture {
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

    /// The app's GraphQL as the owner, which must succeed.
    async fn gql(&self, query: &str) -> Value {
        self.gql_as(self.owner, query)
            .await
            .unwrap_or_else(|error| panic!("{query}: {error}"))
    }

    /// `runRoutineNow` as `user`: the firing, or the error's message.
    async fn run_now_as(&self, user: Uuid, routine: Uuid) -> Result<Value, String> {
        let mutation =
            format!(r#"mutation {{ runRoutineNow(id: "{routine}") {{ {FIRING_FIELDS} }} }}"#);
        let data = self.gql_as(user, &mutation).await?;
        Ok(data["runRoutineNow"].clone())
    }

    /// The routine as `Query.routines` gives it, with its run history.
    async fn routine_gql(&self, routine: Uuid, limit: Option<i32>) -> Value {
        let runs = match limit {
            Some(limit) => format!("runs(limit: {limit})"),
            None => "runs".to_string(),
        };
        let query = format!(
            r#"{{ routines(workspaceId: "{}") {{ id {runs} {{ {FIRING_FIELDS} }} lastRun {{ {FIRING_FIELDS} }} }} }}"#,
            self.workspace
        );
        let data = self.gql(&query).await;
        let all = data["routines"].as_array().unwrap().clone();
        let found = all.into_iter().find(|r| r["id"] == routine.to_string());
        found.expect("the routine is listed")
    }

    /// A personal token of `user`'s.
    async fn token(&self, user: Uuid) -> String {
        let made = auth::create_api_token(&self.engine.db, user, "mcp").await;
        made.unwrap().1
    }

    /// A daily routine at 09:00 acting for `by`.
    async fn daily(&self, by: Uuid, name: &str) -> Routine {
        let new = NewRoutine {
            name: name.into(),
            prompt: "Sum up what moved on the board.".into(),
            every: "daily".into(),
            at: "09:00".into(),
            weekday: None,
        };
        let engine = &self.engine;
        engine
            .create_routine(self.workspace, by, new, None)
            .await
            .unwrap()
    }

    async fn stored(&self, id: Uuid) -> Routine {
        RoutineService::new(&self.engine.db).get(id).await.unwrap()
    }

    /// The routine's firings, newest first.
    async fn firings(&self, routine: Uuid) -> Vec<RoutineFiring> {
        let service = RoutineFiringService::new(&self.engine.db);
        service.of_routine(routine, 50).await.unwrap()
    }

    async fn tick(&self, now: DateTime<Utc>) -> Vec<RoutineFiring> {
        self.engine.fire_due_routines(now).await.unwrap()
    }

    /// The next queued `lumi` job, as the runner claims it.
    async fn claim(&self) -> Option<Job> {
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        let id = Uuid::parse_str(envelope["job"]["id"].as_str()?).unwrap();
        let token = envelope["spec"]["mcp_token"].as_str().unwrap().into();
        Some(Job { id, token })
    }

    async fn complete(&self, job: Uuid, body: Value) {
        let path = format!("/internal/jobs/{job}/complete");
        let (status, answer) = self.post(&path, SERVER_TOKEN, body).await;
        assert_eq!(status, 200, "{answer}");
    }

    async fn reply(&self, job: Uuid, text: &str) {
        self.complete(job, json!({"result": {"reply": text}})).await;
    }

    /// `tools/call` with `bearer`: whether it was an error, and its text.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> (bool, String) {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        let (status, body) = self.post("/mcp", bearer, body).await;
        assert_eq!(status, 200, "{tool}: {body}");
        assert!(!body["error"].is_object(), "{tool} is not served: {body}");
        let result = &body["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        (result["isError"] == true, text.to_string())
    }

    /// A call that must succeed, its answer parsed.
    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let (error, text) = self.call(bearer, tool, arguments.clone()).await;
        assert!(!error, "{tool} {arguments}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    /// The `text` of each action on Lumi's newest reply.
    async fn reply_actions(&self) -> Vec<String> {
        let query = format!(
            r#"{{ lumiMessages(workspaceId: "{}") {{ role routineId actions {{ text }} }} }}"#,
            self.workspace
        );
        let data = self.gql(&query).await;
        let messages = data["lumiMessages"].as_array().unwrap();
        let mut replies = messages
            .iter()
            .filter(|m| m["role"] != "user" && m["routineId"].is_null());
        let reply = replies.next_back().expect("a reply");
        let actions = reply["actions"].as_array().unwrap();
        let texts = actions.iter().map(|a| a["text"].as_str().unwrap().into());
        texts.collect()
    }
}

fn next(routine: &Routine) -> DateTime<Utc> {
    routine
        .next_fire_at
        .expect("an active routine has a next run")
}

/// Each firing's id, status and reason, as either door tells them.
fn told(firings: &Value) -> Vec<(Value, Value, Value)> {
    let all = firings.as_array().expect("a list of firings");
    let rows = all
        .iter()
        .map(|f| (f["id"].clone(), f["status"].clone(), f["reason"].clone()));
    rows.collect()
}

/// Test 1: `run_routine` and `runRoutineNow` each queue one `lumi` job and
/// answer `running`, on a stopped routine and on an active one, and leave
/// its next run where it is.
#[tokio::test]
async fn run_now_fires_a_routine_through_the_tool_and_the_mutation() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let routine = f.daily(f.owner, "Daily recap").await;
    f.engine.stop_routine(routine.id, f.owner).await.unwrap();

    let ran = f
        .ok(&token, "run_routine", json!({"routine": "Daily recap"}))
        .await;
    let firing = f.firings(routine.id).await[0].id.to_string();
    let expected = json!({"routine": "Daily recap", "firing": firing,
        "status": "running", "reason": null});
    assert_eq!(ran, expected);
    let job = f.claim().await.expect("the tool queued a lumi job");
    assert!(f.claim().await.is_none(), "one job");
    assert_eq!(
        f.stored(routine.id).await.next_fire_at,
        None,
        "still stopped"
    );
    f.reply(job.id, "Five tasks moved.").await;

    let fired = f.run_now_as(f.owner, routine.id).await.unwrap();
    assert_eq!(
        (fired["trigger"].clone(), fired["status"].clone()),
        (json!("run_now"), json!("running"))
    );
    assert_eq!(fired["id"], f.firings(routine.id).await[0].id.to_string());
    let job = f.claim().await.expect("the mutation queued a lumi job");
    assert!(f.claim().await.is_none(), "one job");
    assert_eq!(
        f.stored(routine.id).await.next_fire_at,
        None,
        "still stopped"
    );
    f.reply(job.id, "Two tasks moved.").await;

    let active = f.daily(f.member, "Weekly plan").await;
    let fired = f.run_now_as(f.member, active.id).await.unwrap();
    assert_eq!(fired["status"], "running", "{fired}");
    let job = f.claim().await.expect("an active routine runs now too");
    f.reply(job.id, "Planned.").await;
    let ran = f
        .ok(&token, "run_routine", json!({"routine": active.id}))
        .await;
    assert_eq!(ran["status"], "running", "{ran}");
    assert!(f.claim().await.is_some(), "the tool runs an active routine");
    let stored = f.stored(active.id).await;
    assert_eq!(stored.next_fire_at, active.next_fire_at, "next run kept");
    assert_eq!(f.firings(active.id).await.len(), 2);
}

/// Test 2: while a firing runs, both doors are refused with the same
/// sentence and no firing is added.
#[tokio::test]
async fn run_now_is_refused_through_both_doors_while_a_firing_runs() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let fired = f.run_now_as(f.owner, routine.id).await.unwrap();
    assert_eq!(fired["status"], "running", "{fired}");

    let refused = f
        .call(&token, "run_routine", json!({"routine": "Daily recap"}))
        .await;
    assert_eq!(refused, (true, BUSY.to_string()));
    let refused = f.run_now_as(f.owner, routine.id).await;
    assert_eq!(refused, Err(BUSY.to_string()));
    assert_eq!(f.firings(routine.id).await.len(), 1, "nothing added");
}

/// Test 3: a sent, a failed and a skipped firing are told newest first with
/// their reasons by `read_routine.runs`, `list_routines[].last_run`,
/// `Routine.runs` and `Routine.lastRun`; a routine never fired has none.
#[tokio::test]
async fn the_run_history_is_told_newest_first_by_both_doors() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let quiet = f.daily(f.owner, "Weekly plan").await;
    f.engine.stop_routine(quiet.id, f.owner).await.unwrap();
    let first = next(&routine);
    f.tick(first).await;
    let sent = f.claim().await.unwrap();
    f.reply(sent.id, "Five tasks moved.").await;
    f.tick(first + Duration::days(1)).await;
    let failing = f.claim().await.unwrap();
    let skipped = f.tick(first + Duration::days(2)).await;
    assert_eq!(skipped[0].status, "skipped");
    f.complete(failing.id, json!({"error": FAILED})).await;

    let ids: Vec<Value> = f
        .firings(routine.id)
        .await
        .iter()
        .map(|firing| json!(firing.id.to_string()))
        .collect();
    let expected = vec![
        (ids[0].clone(), json!("skipped"), json!(STILL_RUNNING)),
        (ids[1].clone(), json!("failed"), json!(FAILED)),
        (ids[2].clone(), json!("sent"), Value::Null),
    ];
    let read = f
        .ok(&token, "read_routine", json!({"routine": "Daily recap"}))
        .await;
    assert_eq!(told(&read["runs"]), expected, "{read}");
    for run in read["runs"].as_array().unwrap() {
        let mut keys: Vec<&str> = run
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, FIRING_KEYS, "{run}");
        let due = run["due_at"].as_str().unwrap();
        assert!(due.ends_with("+00:00"), "in the workspace's zone: {due}");
    }
    assert_eq!(read["runs"][0]["trigger"], "schedule");
    assert!(read["runs"][2]["finished_at"].is_string(), "{read}");

    let listed = f.ok(&token, "list_routines", json!({})).await;
    let rows = listed["routines"].as_array().unwrap();
    let row = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap().clone();
    assert_eq!(row("Daily recap")["last_run"]["id"], ids[0], "{listed}");
    assert_eq!(row("Weekly plan")["last_run"], Value::Null, "{listed}");

    let gql = f.routine_gql(routine.id, None).await;
    assert_eq!(told(&gql["runs"]), expected, "{gql}");
    assert_eq!(gql["lastRun"]["id"], ids[0]);
    assert_eq!(gql["lastRun"]["reason"], STILL_RUNNING);
    let one = f.routine_gql(routine.id, Some(1)).await;
    assert_eq!(told(&one["runs"]), expected[..1].to_vec());

    let never = f
        .ok(&token, "read_routine", json!({"routine": "Weekly plan"}))
        .await;
    assert_eq!(never["runs"], json!([]), "{never}");
    let never = f.routine_gql(quiet.id, None).await;
    assert_eq!(
        (never["runs"].clone(), never["lastRun"].clone()),
        (json!([]), Value::Null)
    );
}

/// Test 4: a firing's Lumi is refused `run_routine` as asked-only; a
/// conversation's Lumi runs it, and its reply lists the action.
#[tokio::test]
async fn a_firings_lumi_is_refused_and_a_conversations_lumi_runs_it() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    f.tick(next(&routine)).await;
    let firing = f.claim().await.unwrap();
    let arguments = json!({"routine": "Daily recap"});
    let refused = f
        .call(&firing.token, "run_routine", arguments.clone())
        .await;
    assert_eq!(refused, (true, ASKED_ONLY.to_string()));
    assert_eq!(f.firings(routine.id).await.len(), 1, "nothing fired");
    f.reply(firing.id, "Nothing moved.").await;

    let ask = format!(
        r#"mutation {{ askLumi(workspaceId: "{}", text: "Run the daily recap now.") {{ id }} }}"#,
        f.workspace
    );
    f.gql(&ask).await;
    let asked = f.claim().await.expect("the conversation's job");
    let ran = f.ok(&asked.token, "run_routine", arguments).await;
    assert_eq!(ran["status"], "running", "{ran}");
    assert_eq!(ran["routine"], "Daily recap");
    f.reply(asked.id, "It is running now.").await;
    let actions = f.reply_actions().await;
    assert!(
        actions.iter().any(|a| a == "Ran the routine Daily recap"),
        "{actions:?}"
    );
}

/// Test 5: a person outside the routine's workspace is told there is no such
/// routine by the tool and by the mutation, and nothing fires.
#[tokio::test]
async fn a_non_member_gets_no_such_routine_through_both_doors() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let token = f.token(f.outsider).await;
    let arguments = json!({"routine": routine.id, "workspace": f.garden});
    let refused = f.call(&token, "run_routine", arguments).await;
    let sentence = format!("no such routine: {}", routine.id);
    assert_eq!(refused, (true, sentence.clone()));
    let refused = f.run_now_as(f.outsider, routine.id).await;
    assert_eq!(refused, Err(sentence));
    assert!(f.firings(routine.id).await.is_empty(), "nothing fired");
    assert!(f.claim().await.is_none(), "no job queued");
}
