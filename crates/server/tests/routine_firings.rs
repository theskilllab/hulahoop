//! Acceptance tests for routines firing on the clock: a firing is a `lumi`
//! runner job whose payload carries `routine`, and its answer is posted in
//! Lumi's panel as the routine's report. Failed and skipped firings are only
//! rows in `routine_firings`, with their reason.
//!
//! The clock is `Engine::fire_due_routines(now)`, called with the time each
//! test chooses; jobs are claimed and completed the way the runner does.

use async_graphql::Request;
use chrono::{DateTime, Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use hulahoop_server::routines::routine::{NewRoutine, Routine, RoutineFiring};
use hulahoop_server::services::{RoutineFiringService, RoutineService, RunnerJobService};
use serde_json::{json, Value};
use sqlx::AssertSqlSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-routine-firings";
const LUMI_MODEL: &str = "opencode-go/model-x";
const ASKED_ONLY: &str = "Lumi does this only when a person asks for it in the conversation.";
const STILL_RUNNING: &str = "the previous firing was still running";
const NO_HARNESS: &str = "Lumi has no harness yet. Pick one under Settings → Workspace.";
const NOT_MEMBER: &str =
    "Amy is no longer a member of this workspace, and the routine acts for them";
const UNCLAIMED: &str = "no runner picked the routine up within 30 minutes";
const EMPTY: &str = "Lumi answered with nothing";

/// "Local" with its owner Rosa Park, a member Amy, a project with a
/// repository and TSK-1 in Backlog; Lumi has a harness. Its zone is UTC.
struct Fixture {
    engine: Arc<Engine>,
    http: reqwest::Client,
    base: String,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    member: Uuid,
}

/// A `lumi` job the runner claimed.
struct Job {
    id: Uuid,
    token: String,
    payload: Value,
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

async fn seed(db: &Db, workspace: Uuid) -> Uuid {
    let (project, repo, task, amy) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let rows = [
        ("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Alpha','TSK',THEN)", vec![project, workspace]),
        ("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'alpha','/tmp/repo','1',THEN)", vec![repo, project]),
        ("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,null,'TSK-1',1,'Task TSK-1','The body.','backlog',THEN,THEN)", vec![task, workspace, project]),
        ("insert into users (id, name, email, created_at) values (?, 'Amy', 'amy@example.test', THEN)", vec![amy]),
        ("insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')", vec![workspace, amy]),
    ];
    for (sql, binds) in rows {
        exec(db, &sql.replace("THEN", THEN), &binds).await;
    }
    amy
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-routine-firings-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    exec(
        &db,
        "update users set name = 'Rosa Park' where id = ?",
        &[owner],
    )
    .await;
    let member = seed(&db, workspace).await;
    let engine = Arc::new(Engine::new(db));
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

    async fn gql(&self, query: &str) -> Value {
        let request = Request::new(query).data(CurrentUser { id: self.owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        assert!(response.errors.is_empty(), "{query}: {:?}", response.errors);
        response.data.into_json().unwrap()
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

    async fn routine(&self, id: Uuid) -> Routine {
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
        let row = RunnerJobService::new(&self.engine.db)
            .get(id)
            .await
            .unwrap();
        Some(Job {
            id,
            token: envelope["spec"]["mcp_token"].as_str().unwrap().into(),
            payload: serde_json::from_str(&row.payload).unwrap(),
        })
    }

    async fn complete(&self, job: Uuid, body: Value) {
        let path = format!("/internal/jobs/{job}/complete");
        let (status, answer) = self.post(&path, SERVER_TOKEN, body).await;
        assert_eq!(status, 200, "{answer}");
    }

    async fn reply(&self, job: Uuid, text: &str) {
        self.complete(job, json!({"result": {"reply": text}})).await;
    }

    /// The panel's messages that are a routine's report.
    async fn reports(&self) -> Vec<Value> {
        let query = format!(
            r#"{{ lumiMessages(workspaceId: "{}") {{ role body routineId title }} }}"#,
            self.workspace
        );
        let data = self.gql(&query).await;
        let all = data["lumiMessages"].as_array().unwrap().clone();
        all.into_iter()
            .filter(|m| !m["routineId"].is_null())
            .collect()
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = format!("select count(*) from {table}");
        let db = &self.engine.db;
        sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(&db.pool)
            .await
            .unwrap()
    }

    /// `tools/call` with `bearer`: whether it was an error, and its text.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> (bool, String) {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        let (status, body) = self.post("/mcp", bearer, body).await;
        assert_eq!(status, 200, "{tool}: {body}");
        let result = &body["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        (result["isError"] == true, text.to_string())
    }
}

fn next(routine: &Routine) -> DateTime<Utc> {
    routine
        .next_fire_at
        .expect("an active routine has a next run")
}

fn statuses(firings: &[RoutineFiring]) -> Vec<(&str, Option<&str>)> {
    let pairs = firings
        .iter()
        .map(|f| (f.status.as_str(), f.reason.as_deref()));
    pairs.collect()
}

/// Test 1 and 8: a tick at the routine's time queues one job; its answer is
/// one report in the panel, titled by the server, and no task is made.
#[tokio::test]
async fn a_firing_posts_its_report_in_lumis_panel() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let at = next(&routine);
    let fired = f.tick(at).await;
    assert_eq!(fired.len(), 1);
    assert_eq!(
        (fired[0].trigger.as_str(), fired[0].status.as_str()),
        ("schedule", "running")
    );
    let job = f.claim().await.expect("the firing queued a lumi job");
    assert!(f.claim().await.is_none(), "one job");
    let title = format!("Daily recap · {}", at.format("%-d %b"));
    assert_eq!(job.payload["routine"]["id"], json!(routine.id.to_string()));
    assert_eq!(job.payload["routine"]["title"], json!(title));
    assert_eq!(job.payload["asked_by"], json!(f.owner.to_string()));

    let issues = f.count("issues").await;
    f.reply(job.id, "Five tasks moved.").await;
    assert_eq!(f.count("issues").await, issues, "a firing makes no task");
    let firings = f.firings(routine.id).await;
    assert_eq!(statuses(&firings), [("sent", None)]);
    let reports = f.reports().await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0]["routineId"], json!(routine.id.to_string()));
    assert_eq!(reports[0]["title"], json!(title));
    assert_eq!(reports[0]["body"], json!("Five tasks moved."));
    let stored: Uuid = sqlx::query_scalar("select id from lumi_messages where routine_id = ?")
        .bind(routine.id)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(firings[0].message_id, Some(stored));
}

/// Test 2: a stopped routine never fires on the clock; started again, it
/// fires at its next time.
#[tokio::test]
async fn a_stopped_routine_fires_only_after_it_is_started() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    f.engine.stop_routine(routine.id, f.owner).await.unwrap();
    assert!(f.tick(next(&routine) + Duration::days(30)).await.is_empty());
    assert!(f.firings(routine.id).await.is_empty());
    assert!(f.claim().await.is_none());

    let started = f.engine.start_routine(routine.id, f.owner).await.unwrap();
    assert_eq!(f.tick(next(&started)).await.len(), 1);
    assert!(f.claim().await.is_some());
}

/// Test 2: Run now fires a stopped routine, leaves its next run alone, and is
/// refused while that firing runs.
#[tokio::test]
async fn run_now_fires_a_stopped_routine_once_at_a_time() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    f.engine.stop_routine(routine.id, f.owner).await.unwrap();
    let before = f.routine(routine.id).await.next_fire_at;

    let fired = f
        .engine
        .run_routine_now(routine.id, f.member)
        .await
        .unwrap();
    assert_eq!(
        (fired.trigger.as_str(), fired.status.as_str()),
        ("run_now", "running")
    );
    assert_eq!(f.routine(routine.id).await.next_fire_at, before);
    let job = f.claim().await.expect("run now queued a job");
    assert_eq!(
        job.payload["asked_by"],
        json!(f.owner.to_string()),
        "acts for its person"
    );

    let refused = f.engine.run_routine_now(routine.id, f.owner).await;
    let refused = refused.expect_err("refused while running").to_string();
    assert_eq!(
        refused,
        "Daily recap is still running; wait for it to finish"
    );
    assert_eq!(f.firings(routine.id).await.len(), 1, "nothing inserted");
}

/// Test 3: a deleted routine keeps its reports and never fires again; a
/// firing running when it was deleted still posts its report.
#[tokio::test]
async fn a_deleted_routine_keeps_its_reports_and_stops_firing() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let first = next(&routine);
    f.tick(first).await;
    let job = f.claim().await.unwrap();
    f.reply(job.id, "Five tasks moved.").await;
    f.tick(first + Duration::days(1)).await;
    let running = f.claim().await.unwrap();
    f.engine.delete_routine(routine.id, f.owner).await.unwrap();
    f.reply(running.id, "Two tasks moved.").await;

    assert!(f.tick(first + Duration::days(5)).await.is_empty());
    assert!(f.claim().await.is_none());
    let bodies: Vec<_> = f
        .reports()
        .await
        .into_iter()
        .map(|m| m["body"].clone())
        .collect();
    assert_eq!(
        bodies,
        [json!("Five tasks moved."), json!("Two tasks moved.")]
    );
    assert_eq!(
        statuses(&f.firings(routine.id).await),
        [("sent", None), ("sent", None)]
    );
}

/// Test 4: a job that ends in an error fails the firing and posts nothing; a
/// tick while one runs is skipped with no second job; the time after fires.
#[tokio::test]
async fn an_error_fails_a_firing_and_a_busy_routine_is_skipped() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let first = next(&routine);
    f.tick(first).await;
    let job = f.claim().await.unwrap();
    f.complete(job.id, json!({"error": "the model refused the key"}))
        .await;
    let failed = f.firings(routine.id).await;
    assert_eq!(
        statuses(&failed),
        [("failed", Some("the model refused the key"))]
    );
    assert!(f.reports().await.is_empty());

    f.tick(first + Duration::days(1)).await;
    let running = f.claim().await.unwrap();
    let skipped = f.tick(first + Duration::days(2)).await;
    assert_eq!(statuses(&skipped), [("skipped", Some(STILL_RUNNING))]);
    assert!(f.claim().await.is_none(), "no second job");

    f.reply(running.id, "Five tasks moved.").await;
    let fired = f.tick(first + Duration::days(3)).await;
    assert_eq!(statuses(&fired), [("running", None)]);
}

/// Test 5: three missed times make one firing, and the next run is after now.
#[tokio::test]
async fn a_late_tick_fires_once_for_every_missed_time() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let missed = next(&routine);
    let now = missed + Duration::days(2) + Duration::hours(3);
    let fired = f.tick(now).await;
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].due_at, missed);
    assert!(f.claim().await.is_some());
    assert!(f.claim().await.is_none(), "exactly one job");
    let moved = next(&f.routine(routine.id).await);
    assert_eq!(moved, missed + Duration::days(3));
    assert!(f.tick(now + Duration::minutes(1)).await.is_empty());
}

/// Test 6: the second firing's message carries the first report; `history`
/// stays empty.
#[tokio::test]
async fn the_next_firing_is_given_the_earlier_report() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let first = next(&routine);
    f.tick(first).await;
    let job = f.claim().await.unwrap();
    f.reply(job.id, "Five tasks moved since Monday.").await;
    f.tick(first + Duration::days(1)).await;

    let second = f.claim().await.unwrap();
    let message = second.payload["message"].as_str().unwrap();
    let title = format!("Daily recap · {}", first.format("%-d %b"));
    assert!(message.contains(&title), "{message}");
    assert!(
        message.contains("Five tasks moved since Monday."),
        "{message}"
    );
    assert!(
        message.contains("Sum up what moved on the board."),
        "{message}"
    );
    assert_eq!(second.payload["history"], json!([]));
}

/// Test 7: a firing's token reads but cannot mark a task Ready or make a
/// routine; a conversation's token can mark it.
#[tokio::test]
async fn a_firing_cannot_mark_a_task_ready_or_make_a_routine() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    f.tick(next(&routine)).await;
    let job = f.claim().await.unwrap();
    let mark = json!({"task": "TSK-1", "as": "ready"});
    let made = json!({"name": "Other", "prompt": "Hi.", "every": "daily", "at": "10:00"});
    let refused = f.call(&job.token, "mark_task", mark.clone()).await;
    assert_eq!(refused, (true, ASKED_ONLY.to_string()));
    let refused = f.call(&job.token, "create_routine", made).await;
    assert_eq!(refused, (true, ASKED_ONLY.to_string()));
    let (error, listed) = f.call(&job.token, "list_tasks", json!({})).await;
    assert!(!error && listed.contains("TSK-1"), "{listed}");
    f.reply(job.id, "Nothing moved.").await;

    let ask = format!(
        r#"mutation {{ askLumi(workspaceId: "{}", text: "Mark the first task ready.") {{ id }} }}"#,
        f.workspace
    );
    f.gql(&ask).await;
    let asked = f.claim().await.unwrap();
    let (error, marked) = f.call(&asked.token, "mark_task", mark).await;
    assert!(!error, "{marked}");
}

/// Test 9: a routine whose person left the workspace, or a workspace with no
/// harness, keeps a failed firing with its reason and queues nothing.
#[tokio::test]
async fn a_firing_that_cannot_start_is_kept_as_failed() {
    let f = fixture().await;
    let amys = f.daily(f.member, "Amy digest").await;
    let rosas = f.daily(f.owner, "Daily recap").await;
    let db = &f.engine.db;
    let gone = "delete from workspace_members where user_id = ?";
    exec(db, gone, &[f.member]).await;
    let harness = "update workspaces set lumi_harness = null where id = ?";
    exec(db, harness, &[f.workspace]).await;

    f.tick(next(&rosas).max(next(&amys))).await;
    assert_eq!(
        statuses(&f.firings(amys.id).await),
        [("failed", Some(NOT_MEMBER))]
    );
    assert_eq!(
        statuses(&f.firings(rosas.id).await),
        [("failed", Some(NO_HARNESS))]
    );
    assert!(f.claim().await.is_none(), "no job queued");
}

/// Test 10: a job nobody claims for 30 minutes fails the firing and the job;
/// the next time fires, and an empty reply fails it with nothing posted.
#[tokio::test]
async fn an_unclaimed_firing_expires_and_an_empty_reply_fails() {
    let f = fixture().await;
    let routine = f.daily(f.owner, "Daily recap").await;
    let first = next(&routine);
    f.tick(first).await;
    let job = f.firings(routine.id).await[0].job_id.unwrap();
    f.tick(first + Duration::minutes(31)).await;
    assert_eq!(
        statuses(&f.firings(routine.id).await),
        [("failed", Some(UNCLAIMED))]
    );
    let row = RunnerJobService::new(&f.engine.db).get(job).await.unwrap();
    assert_eq!(row.status, "failed");

    f.tick(first + Duration::days(1)).await;
    let claimed = f.claim().await.expect("the next time fires");
    f.reply(claimed.id, "").await;
    let latest = f.firings(routine.id).await;
    assert_eq!(statuses(&latest[..1]), [("failed", Some(EMPTY))]);
    assert!(f.reports().await.is_empty());
}
