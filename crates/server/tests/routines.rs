//! Acceptance tests for routines through the person tools (`/mcp`) and the
//! app's GraphQL: both doors call the same engine methods, so they do the
//! same thing and refuse with the same sentence.
//!
//! What these tests fix (the task's "Person tools" and "GraphQL"):
//! - Eight person tools: `list_routines`, `read_routine`, `create_routine`,
//!   `update_routine`, `stop_routine`, `start_routine`, `delete_routine`,
//!   `set_time_zone`; a routine is named by id or by exact name in any case.
//! - A routine's answer carries `next_run` in RFC 3339 with the workspace
//!   zone's offset; GraphQL's `nextRunAt` is UTC.
//! - A routine a Lumi job made knows the job, and the job's reply lists it in
//!   `createdRoutines`, deleted or not.
//! - Only an owner sets the time zone; the snapshot and next runs follow it.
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

const SERVER_TOKEN: &str = "server-token-for-routines";
const LUMI_MODEL: &str = "opencode-go/model-x";

const NOT_OWNER: &str = "only an owner can do that";
const NOT_MEMBER: &str = "you are not a member of this workspace";
const BAD_ZONE: &str =
    "Mars/Olympus is not a time zone this server knows; use an IANA name like Asia/Jakarta";
const BAD_AT: &str = "25:99 is not a time of day; write it as HH:MM, 24-hour, like 18:00";

/// The fields of a `Routine` the tests read.
const ROUTINE_FIELDS: &str = "id workspaceId name prompt every at weekday schedule timeZone active nextRunAt createdAt forName deleted";

/// "Local" with its owner, a member who is not an owner, and an outsider who
/// belongs to no workspace.
struct Fixture {
    engine: Arc<Engine>,
    http: reqwest::Client,
    base: String,
    dir: PathBuf,
    workspace: Uuid,
    /// "Rosa Park", the owner, who asks Lumi.
    owner: Uuid,
    /// "Amy", a member.
    member: Uuid,
    /// "Noor", in no workspace.
    outsider: Uuid,
}

/// A Lumi job the runner claimed: its id and its token.
struct Job {
    id: Uuid,
    token: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A project with one repository, which a Lumi job needs for its dev shell.
async fn seed_project(db: &Db, workspace: Uuid) {
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let then = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Alpha','TSK',?)")
        .bind(project).bind(workspace).bind(&then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'alpha','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(&then)
        .execute(&db.pool).await.unwrap();
}

async fn seed_user(db: &Db, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into users (id, name, email, created_at) values (?, ?, ?, ?)")
        .bind(id)
        .bind(name)
        .bind(format!("{}@example.test", name.to_lowercase()))
        .bind(Utc::now().to_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-routines-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    sqlx::query("update users set name = 'Rosa Park' where id = ?")
        .bind(owner)
        .execute(&db.pool)
        .await
        .unwrap();
    let member = seed_user(&db, "Amy").await;
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(workspace)
    .bind(member)
    .execute(&db.pool)
    .await
    .unwrap();
    let outsider = seed_user(&db, "Noor").await;
    seed_project(&db, workspace).await;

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
        outsider,
    }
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

    /// The app's GraphQL as the owner, which must succeed.
    async fn gql(&self, query: &str) -> Value {
        self.gql_as(self.owner, query)
            .await
            .unwrap_or_else(|error| panic!("{query}: {error}"))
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

    /// A personal token of `user`'s.
    async fn token(&self, user: Uuid) -> String {
        auth::create_api_token(&self.engine.db, user, "mcp")
            .await
            .unwrap()
            .1
    }

    /// A Lumi job the owner asked for, claimed as the runner does.
    async fn lumi(&self) -> Job {
        let mutation = format!(
            r#"mutation {{ askLumi(workspaceId: "{}", text: "Recap my day every evening.") {{ id }} }}"#,
            self.workspace
        );
        self.gql(&mutation).await;
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        let id = envelope["job"]["id"].as_str();
        let id = Uuid::parse_str(id.unwrap_or_else(|| panic!("no Lumi job: {envelope}"))).unwrap();
        let token = envelope["spec"]["mcp_token"].as_str().unwrap().to_string();
        Job { id, token }
    }

    async fn complete(&self, job: Uuid) {
        let path = format!("/internal/jobs/{job}/complete");
        let result = json!({"result": {"reply": "Done: it runs each evening."}});
        let (status, body) = self.post(&path, SERVER_TOKEN, result).await;
        assert_eq!(status, 200, "{body}");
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

    /// A daily routine at 09:00 made by the owner's token.
    async fn daily(&self, bearer: &str, name: &str) -> Value {
        let arguments = json!({"name": name, "prompt": "List what moved since yesterday.",
            "every": "daily", "at": "09:00"});
        self.ok(bearer, "create_routine", arguments).await
    }

    /// `Query.routines` of the workspace, as the owner reads it.
    async fn routines(&self) -> Vec<Value> {
        let query = format!(
            r#"{{ routines(workspaceId: "{}") {{ {ROUTINE_FIELDS} }} }}"#,
            self.workspace
        );
        self.gql(&query).await["routines"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// The routine's `created_job_id` as stored.
    async fn created_job(&self, routine: &str) -> Option<Uuid> {
        sqlx::query_scalar("select created_job_id from routines where id = ?")
            .bind(Uuid::parse_str(routine).unwrap())
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// `createdRoutines` of the newest reply.
    async fn created_routines(&self) -> Value {
        let query = format!(
            r#"{{ lumiMessages(workspaceId: "{}") {{ role createdRoutines {{ {ROUTINE_FIELDS} }} }} }}"#,
            self.workspace
        );
        let data = self.gql(&query).await;
        let messages = data["lumiMessages"].as_array().unwrap();
        let reply = messages.iter().rev().find(|m| m["role"] != "user");
        reply.expect("a reply")["createdRoutines"].clone()
    }

    async fn time_zone(&self) -> Value {
        let data = self.gql("{ workspaces { id timeZone } }").await;
        let workspaces = data["workspaces"].as_array().unwrap().clone();
        let local = workspaces
            .into_iter()
            .find(|w| w["id"] == self.workspace.to_string());
        local.expect("Local is listed")["timeZone"].clone()
    }
}

/// A person's token makes, lists, reads, changes, stops, starts and deletes
/// a routine; a deleted routine leaves the list and cannot be read.
#[tokio::test]
async fn a_persons_token_manages_a_routine_from_start_to_end() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let arguments = json!({"name": "Weekly plan", "prompt": "Draft the week's plan.",
        "every": "weekly", "at": "08:30", "weekday": "monday"});
    let made = f.ok(&token, "create_routine", arguments).await;
    for (field, value) in [
        ("name", json!("Weekly plan")),
        ("prompt", json!("Draft the week's plan.")),
        ("every", json!("weekly")),
        ("at", json!("08:30")),
        ("weekday", json!("monday")),
        ("time_zone", json!("UTC")),
        ("active", json!(true)),
        ("for", json!("Rosa Park")),
    ] {
        assert_eq!(made[field], value, "{field}: {made}");
    }
    assert!(
        made["schedule"].as_str().is_some_and(|s| !s.is_empty()),
        "{made}"
    );
    let next = made["next_run"].as_str().expect("an active routine runs");
    assert!(next.ends_with("T08:30:00+00:00"), "{next}");
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(f.created_job(&id).await, None, "a person's token is no job");

    let listed = f.ok(&token, "list_routines", json!({})).await;
    assert_eq!(listed["time_zone"], "UTC");
    assert_eq!(listed["time_zone_set"], false);
    assert_eq!(listed["routines"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["routines"][0]["id"], id.as_str());

    let changed = f
        .ok(
            &token,
            "update_routine",
            json!({"routine": id, "name": "Monday plan", "prompt": "Draft the plan."}),
        )
        .await;
    assert_eq!(
        (changed["name"].clone(), changed["prompt"].clone()),
        (json!("Monday plan"), json!("Draft the plan."))
    );
    let stopped = f.ok(&token, "stop_routine", json!({"routine": id})).await;
    assert_eq!(
        (stopped["active"].clone(), stopped["next_run"].clone()),
        (json!(false), Value::Null)
    );
    let started = f.ok(&token, "start_routine", json!({"routine": id})).await;
    assert_eq!(started["active"], true);
    assert!(started["next_run"].is_string(), "{started}");

    let deleted = f.ok(&token, "delete_routine", json!({"routine": id})).await;
    assert_eq!(deleted, json!({"deleted": "Monday plan"}));
    let listed = f.ok(&token, "list_routines", json!({})).await;
    assert_eq!(listed["routines"], json!([]));
    let refusal = f
        .refused(&token, "read_routine", json!({"routine": id}))
        .await;
    assert_eq!(refusal, format!("no such routine: {id}"));
}

/// `routine` is an id or the exact name in any case.
#[tokio::test]
async fn a_routine_is_named_by_id_or_by_name_in_any_case() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let made = f.daily(&token, "Daily recap").await;
    let by_name = f
        .ok(&token, "read_routine", json!({"routine": "DAILY recap"}))
        .await;
    assert_eq!(by_name["id"], made["id"]);
    let by_id = f
        .ok(&token, "read_routine", json!({"routine": made["id"]}))
        .await;
    assert_eq!(by_id["name"], "Daily recap");
    let refusal = f
        .refused(&token, "read_routine", json!({"routine": "Daily"}))
        .await;
    assert_eq!(refusal, "no such routine: Daily");
}

/// Done when 1: a Lumi job that calls `create_routine` leaves a routine that
/// knows the job, and the job's reply names it in `createdRoutines`, still
/// once it is deleted.
#[tokio::test]
async fn a_routine_lumi_made_is_listed_with_its_reply() {
    let f = fixture().await;
    let job = f.lumi().await;
    let made = f.daily(&job.token, "Daily recap").await;
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(f.created_job(&id).await, Some(job.id));
    f.complete(job.id).await;

    let created = f.created_routines().await;
    assert_eq!(created.as_array().map(Vec::len), Some(1), "{created}");
    assert_eq!(created[0]["id"], id.as_str());
    assert_eq!(created[0]["name"], "Daily recap");
    assert_eq!(created[0]["deleted"], false);

    let mutation = format!(r#"mutation {{ deleteRoutine(id: "{id}") }}"#);
    assert_eq!(f.gql(&mutation).await["deleteRoutine"], true);
    let created = f.created_routines().await;
    assert_eq!(
        created[0]["id"],
        id.as_str(),
        "a deleted one is still listed"
    );
    assert_eq!(created[0]["deleted"], true);
}

/// Done when 2 ("Change time"): `updateRoutine` with only `at` changes the
/// time, the schedule's sentence and the next run.
#[tokio::test]
async fn update_routine_with_only_at_moves_the_schedule_and_the_next_run() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let id = f.daily(&token, "Daily recap").await["id"].clone();
    let before = f.routines().await[0].clone();
    let mutation =
        format!(r#"mutation {{ updateRoutine(id: {id}, at: "17:45") {{ {ROUTINE_FIELDS} }} }}"#);
    let after = f.gql(&mutation).await["updateRoutine"].clone();
    assert_eq!(after["at"], "17:45");
    assert_eq!(after["name"], before["name"], "nothing else changes");
    assert_ne!(after["schedule"], before["schedule"]);
    assert_ne!(after["nextRunAt"], before["nextRunAt"]);
    let next = after["nextRunAt"].as_str().unwrap();
    assert!(
        next.contains("T17:45:00"),
        "UTC, since no zone is set: {next}"
    );
}

/// GraphQL's stop, start, delete and list do what the tools do; a stranger
/// reads the non-member sentence from `routines` and `no such routine` from a
/// mutation.
#[tokio::test]
async fn the_graphql_routine_mutations_do_what_the_tools_do() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let id = f.daily(&token, "Daily recap").await["id"].clone();
    let routines = f.routines().await;
    assert_eq!(routines.len(), 1);
    let listed = &routines[0];
    assert_eq!(
        (listed["weekday"].clone(), listed["timeZone"].clone()),
        (Value::Null, json!("UTC"))
    );
    assert_eq!(
        (listed["forName"].clone(), listed["deleted"].clone()),
        (json!("Rosa Park"), json!(false))
    );

    let stop = format!(r#"mutation {{ stopRoutine(id: {id}) {{ active nextRunAt }} }}"#);
    let stopped = f.gql(&stop).await["stopRoutine"].clone();
    assert_eq!(stopped, json!({"active": false, "nextRunAt": null}));
    let start = format!(r#"mutation {{ startRoutine(id: {id}) {{ active nextRunAt }} }}"#);
    let started = f.gql(&start).await["startRoutine"].clone();
    assert_eq!(started["active"], true);
    assert!(started["nextRunAt"].is_string(), "{started}");

    let list = format!(r#"{{ routines(workspaceId: "{}") {{ id }} }}"#, f.workspace);
    assert_eq!(
        f.gql_as(f.outsider, &list).await,
        Err(NOT_MEMBER.to_string())
    );
    let refused = f.gql_as(f.outsider, &stop).await;
    let bare = id.as_str().unwrap();
    assert_eq!(refused, Err(format!("no such routine: {bare}")));

    let delete = format!(r#"mutation {{ deleteRoutine(id: {id}) }}"#);
    assert_eq!(f.gql(&delete).await["deleteRoutine"], true);
    assert!(
        f.routines().await.is_empty(),
        "a deleted routine is not listed"
    );
}

/// An owner sets the time zone through the tool and through GraphQL;
/// `Workspace.timeZone`, Lumi's snapshot and an active routine's next run
/// follow it.
#[tokio::test]
async fn an_owner_sets_the_time_zone_and_the_next_runs_follow() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    f.daily(&token, "Daily recap").await;
    assert_eq!(f.time_zone().await, Value::Null, "never set");
    let snapshot = f.engine.lumi_snapshot(f.workspace, f.owner).await.unwrap();
    assert_eq!(
        (
            snapshot["time_zone"].clone(),
            snapshot["time_zone_set"].clone()
        ),
        (json!("UTC"), json!(false))
    );

    let set = f
        .ok(
            &token,
            "set_time_zone",
            json!({"time_zone": "Asia/Jakarta"}),
        )
        .await;
    assert_eq!(set["time_zone"], "Asia/Jakarta");
    let moved = &set["routines"][0];
    assert_eq!(moved["name"], "Daily recap");
    let next = moved["next_run"].as_str().unwrap();
    assert!(next.ends_with("T09:00:00+07:00"), "{next}");
    assert_eq!(f.time_zone().await, "Asia/Jakarta");
    let read = f
        .ok(&token, "read_routine", json!({"routine": "Daily recap"}))
        .await;
    assert_eq!(read["time_zone"], "Asia/Jakarta");
    let utc = f.routines().await[0]["nextRunAt"].clone();
    assert!(
        utc.as_str().unwrap().contains("T02:00:00"),
        "09:00 in Jakarta is 02:00 UTC: {utc}"
    );
    let snapshot = f.engine.lumi_snapshot(f.workspace, f.owner).await.unwrap();
    assert_eq!(
        (
            snapshot["time_zone"].clone(),
            snapshot["time_zone_set"].clone()
        ),
        (json!("Asia/Jakarta"), json!(true))
    );

    let mutation = format!(
        r#"mutation {{ setWorkspaceTimeZone(workspaceId: "{}", timeZone: "Europe/Paris") {{ id timeZone }} }}"#,
        f.workspace
    );
    let workspace = f.gql(&mutation).await["setWorkspaceTimeZone"].clone();
    assert_eq!(workspace["timeZone"], "Europe/Paris");
    assert_eq!(f.time_zone().await, "Europe/Paris");
}

/// A member who is not an owner is refused the time zone by both doors, and
/// a zone the server does not know is refused by both with one sentence.
#[tokio::test]
async fn the_time_zone_is_refused_alike_through_both_doors() {
    let f = fixture().await;
    let member = f.token(f.member).await;
    let tool = f
        .refused(
            &member,
            "set_time_zone",
            json!({"time_zone": "Asia/Jakarta"}),
        )
        .await;
    assert_eq!(tool, NOT_OWNER);
    let set = |zone: &str| {
        format!(
            r#"mutation {{ setWorkspaceTimeZone(workspaceId: "{}", timeZone: "{zone}") {{ id }} }}"#,
            f.workspace
        )
    };
    let app = f.gql_as(f.member, &set("Asia/Jakarta")).await;
    assert_eq!(app, Err(NOT_OWNER.to_string()));

    let owner = f.token(f.owner).await;
    let tool = f
        .refused(
            &owner,
            "set_time_zone",
            json!({"time_zone": "Mars/Olympus"}),
        )
        .await;
    assert_eq!(tool, BAD_ZONE);
    let app = f.gql_as(f.owner, &set("Mars/Olympus")).await;
    assert_eq!(app, Err(BAD_ZONE.to_string()));
    assert_eq!(f.time_zone().await, Value::Null, "nothing was set");
}

/// One refusal read through both doors: a bad `at` is refused by
/// `update_routine` and by `updateRoutine` with the same words.
#[tokio::test]
async fn a_bad_time_is_refused_alike_by_the_tool_and_the_mutation() {
    let f = fixture().await;
    let token = f.token(f.owner).await;
    let id = f.daily(&token, "Daily recap").await["id"].clone();
    let tool = f
        .refused(
            &token,
            "update_routine",
            json!({"routine": id, "at": "25:99"}),
        )
        .await;
    assert_eq!(tool, BAD_AT);
    let mutation = format!(r#"mutation {{ updateRoutine(id: {id}, at: "25:99") {{ id }} }}"#);
    assert_eq!(f.gql_as(f.owner, &mutation).await, Err(BAD_AT.to_string()));
    assert_eq!(f.routines().await[0]["at"], "09:00", "nothing changed");
}

/// Undo: a Lumi `create_routine` stores `delete_routine` with the new id as
/// its inverse, and `undoLumiAction` removes the routine.
#[tokio::test]
async fn undoing_a_lumi_create_routine_deletes_the_routine() {
    let f = fixture().await;
    let job = f.lumi().await;
    let id = f.daily(&job.token, "Daily recap").await["id"].clone();
    f.complete(job.id).await;
    let (call, stored): (Uuid, Option<String>) = sqlx::query_as(
        "select id, undo from mcp_calls where caller = 'lumi' and tool = 'create_routine'",
    )
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    let undo: Value = serde_json::from_str(&stored.expect("an undo is stored")).unwrap();
    assert_eq!(undo["tool"], "delete_routine");
    assert_eq!(undo["arguments"]["routine"], id);

    let mutation = format!(r#"mutation {{ undoLumiAction(callId: "{call}") {{ id state }} }}"#);
    f.gql(&mutation).await;
    assert!(f.routines().await.is_empty(), "the routine is deleted");
}
