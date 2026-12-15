//! Acceptance tests for private person notes and the person tools
//! `save_note` and `forget_note` (piece 1 of "Lumi remembers").
//!
//! What these tests fix (the task's Contract and plan):
//! - A person saves in four scopes: `workspace`, `project`, `repository` and
//!   `person`. A `person` note is private: `scope_ref` and `private_to` are
//!   the caller's user id, and nobody else can list, archive, edit or forget
//!   it, nor does any run's index or `search_notes` carry it.
//! - A save never rewrites a note in place: the same note again answers
//!   `already_saved`; a near-duplicate with a changed body, or the note named
//!   in `replaces`, is replaced through `replaced_by`.
//! - A Lumi caller's note has author `lumi`, its row reads "Remembered:
//!   <title>" with Undo, and Undo deletes it (bringing a replaced note back).
//!   Lumi saves at most 3 notes in one answer; a person has no cap.
//!
//! Every refusal also asserts the message is not "there is no tool named",
//! so it cannot pass against a tool that does not exist.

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

const SERVER_TOKEN: &str = "server-token-for-note-tools";
const LUMI_MODEL: &str = "opencode-go/model-x";
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: human\n\nNext: In review\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";
const NO_TOOL: &str = "there is no tool named";
const CAP: &str = "Lumi saves at most 3 notes in one answer.";

/// "Local" with its owner and a second member, a project with a repository,
/// and the Reviewer's queued run on TSK-1, whose spec carries a run's index.
/// "Elsewhere" is a workspace with its own project and repository.
struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    member: Uuid,
    project: Uuid,
    repo: Uuid,
    run: Uuid,
    foreign_project: Uuid,
    foreign_repo: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn seed_project(db: &Db, workspace: Uuid, name: &str, prefix: &str) -> (Uuid, Uuid) {
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let then = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    sqlx::query(
        "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,?,?,?)",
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
    (project, repo)
}

async fn seed_member(db: &Db, workspace: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Bo', 'bo@example.test', ?)",
    )
    .bind(id)
    .bind(Utc::now().to_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(workspace)
    .bind(id)
    .execute(&db.pool)
    .await
    .unwrap();
    id
}

async fn seed_foreign(db: &Db) -> (Uuid, Uuid) {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into workspaces (id, name, slug, default_prefix, created_at) values (?,'Elsewhere','elsewhere','ELS',?)",
    )
    .bind(id)
    .bind((Utc::now() + Duration::minutes(1)).to_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    seed_project(db, id, "Beta", "ELS").await
}

/// TSK-1 with the Developer's finished turn; the Reviewer's run is queued.
async fn seed_run(engine: &Engine, workspace: Uuid) -> Uuid {
    let db = &engine.db;
    let (developer, reviewer, task) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let then = Utc::now() - Duration::seconds(30);
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi',?,?,?)")
            .bind(id).bind(workspace).bind(name).bind(LUMI_MODEL).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,null,null,'TSK-1',1,'Task 1','The body.','in_progress',?,?)")
        .bind(task).bind(workspace).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, summary, created_at, finished_at) values (?,?,null,?,1,'main','prompt','/tmp/dev','succeeded','model-x','Built it.',?,?)")
        .bind(Uuid::now_v7()).bind(task).bind(developer).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    engine
        .start_run(task, Some(reviewer), None)
        .await
        .unwrap()
        .id
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-mcp-notes-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner: Uuid = sqlx::query_scalar("select user_id from workspace_members limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let member = seed_member(&db, workspace).await;
    let (project, repo) = seed_project(&db, workspace, "Alpha", "ALP").await;
    let (foreign_project, foreign_repo) = seed_foreign(&db).await;
    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    engine
        .set_workspace_lumi(workspace, "pi", LUMI_MODEL)
        .await
        .unwrap();
    let run = seed_run(&engine, workspace).await;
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
        member,
        project,
        repo,
        run,
        foreign_project,
        foreign_repo,
    }
}

/// A claimed Lumi job: its id and the token its spec carries.
struct Job {
    id: Uuid,
    token: String,
}

/// One note row as the database holds it.
#[derive(Debug, sqlx::FromRow)]
struct Row {
    scope: String,
    scope_ref: String,
    private_to: Option<Uuid>,
    author: String,
    title: String,
    body: String,
    replaced_by: Option<Uuid>,
    archived_at: Option<String>,
    updated_at: String,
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

    /// `tools/call`'s `result`, or `{"rpc_error": ..}`.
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
        let text = result["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    /// The text of a tool's error, after asserting it is one, and not the
    /// error of a tool that does not exist.
    async fn refused(&self, bearer: &str, tool: &str, arguments: Value) -> String {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], true, "{tool} {arguments}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap().to_string();
        assert!(!text.contains(NO_TOOL), "{tool}: {text}");
        text
    }

    async fn person(&self, user: Uuid) -> String {
        auth::create_api_token(&self.engine.db, user, "mcp")
            .await
            .unwrap()
            .1
    }

    /// The run token as the runner is handed it, and the whole spec.
    async fn run_spec(&self) -> (String, Value) {
        let res = self
            .http
            .get(format!("{}/internal/runs/{}/spec", self.base, self.run))
            .bearer_auth(SERVER_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let spec: Value = res.json().await.unwrap();
        let token = spec["mcp_token"].as_str().unwrap().to_string();
        (token, spec)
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

    /// `askLumi` as the owner, then the runner's claim of the job.
    async fn asked(&self) -> Job {
        let mutation = format!(
            r#"mutation {{ askLumi(workspaceId: "{}", text: "Remember this for me.") {{ id }} }}"#,
            self.workspace
        );
        self.gql_as(self.owner, &mutation)
            .await
            .unwrap_or_else(|error| panic!("askLumi was refused: {error}"));
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        let id = Uuid::parse_str(envelope["job"]["id"].as_str().unwrap()).unwrap();
        let token = envelope["spec"]["mcp_token"].as_str().unwrap().to_string();
        Job { id, token }
    }

    async fn complete(&self, job: Uuid) {
        let (status, body) = self
            .post(
                &format!("/internal/jobs/{job}/complete"),
                SERVER_TOKEN,
                json!({"result": {"reply": "I will remember that."}}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
    }

    /// The newest reply's actions, as the owner sees them.
    async fn actions(&self) -> Vec<Value> {
        let query = format!(
            r#"{{ lumiMessages(workspaceId: "{}") {{ role actions {{ id state text undo }} }} }}"#,
            self.workspace
        );
        let data = self.gql_as(self.owner, &query).await.unwrap();
        let messages = data["lumiMessages"].as_array().unwrap();
        let reply = messages.iter().rev().find(|m| m["role"] == "lumi").unwrap();
        reply["actions"].as_array().unwrap().clone()
    }

    async fn undo(&self, call: Uuid) -> Result<Value, String> {
        let mutation =
            format!(r#"mutation {{ undoLumiAction(callId: "{call}") {{ id state undo }} }}"#);
        self.gql_as(self.owner, &mutation)
            .await
            .map(|data| data["undoLumiAction"].clone())
    }

    async fn newest_lumi_call(&self, tool: &str) -> Uuid {
        sqlx::query_scalar(
            "select id from mcp_calls where caller = 'lumi' and tool = ? order by created_at desc, rowid desc limit 1",
        )
        .bind(tool)
        .fetch_one(&self.engine.db.pool)
        .await
        .unwrap()
    }

    async fn row(&self, id: &Value) -> Option<Row> {
        let id = Uuid::parse_str(id.as_str().unwrap()).unwrap();
        sqlx::query_as("select scope, scope_ref, private_to, author, title, body, replaced_by, archived_at, updated_at from memories where id = ?")
            .bind(id)
            .fetch_optional(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn live_titled(&self, title: &str) -> i64 {
        sqlx::query_scalar(
            "select count(*) from memories where title = ? and replaced_by is null and archived_at is null",
        )
        .bind(title)
        .fetch_one(&self.engine.db.pool)
        .await
        .unwrap()
    }

    async fn notes(&self) -> i64 {
        sqlx::query_scalar("select count(*) from memories")
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// The titles `list_notes` gives `bearer`.
    async fn listed(&self, bearer: &str) -> Vec<String> {
        let listed = self.ok(bearer, "list_notes", json!({})).await;
        listed["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["title"].as_str().unwrap().to_string())
            .collect()
    }

    /// The owner's private note "Answer me in short sentences": its id.
    async fn private_note(&self) -> Value {
        let owner = self.person(self.owner).await;
        let saved = self
            .ok(
                &owner,
                "save_note",
                json!({"scope": "person", "kind": "preference",
                       "title": "Answer me in short sentences",
                       "body": "Rosa reads replies on a phone."}),
            )
            .await;
        assert_eq!(saved["outcome"], "added", "{saved}");
        saved["id"].clone()
    }
}

fn note(scope: &str, title: &str, body: &str) -> Value {
    json!({"scope": scope, "kind": "fact", "title": title, "body": body})
}

// --- A person saves ------------------------------------------------------------

/// Done when 1: a person saves a note in each of the four scopes; each has
/// author `human`, the place it names, and only the `person` one is private.
#[tokio::test]
async fn a_person_saves_a_note_in_each_of_the_four_scopes() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let place = |scope: &str, extra: Value| {
        let mut args = note(scope, &format!("A {scope} note"), "It holds.");
        for (key, value) in extra.as_object().unwrap() {
            args[key] = value.clone();
        }
        args
    };
    let cases = [
        (
            "workspace",
            place("workspace", json!({})),
            String::new(),
            None,
        ),
        (
            "project",
            place("project", json!({"project": f.project.to_string()})),
            f.project.to_string(),
            None,
        ),
        (
            "repository",
            place("repository", json!({"repository": f.repo.to_string()})),
            f.repo.to_string(),
            None,
        ),
        (
            "person",
            place("person", json!({})),
            f.owner.to_string(),
            Some(f.owner),
        ),
    ];
    for (scope, args, scope_ref, private_to) in cases {
        let saved = f.ok(&owner, "save_note", args).await;
        assert_eq!(saved["scope"], scope, "{saved}");
        assert_eq!(saved["outcome"], "added", "{saved}");
        assert_eq!(saved["replaced"], Value::Null, "{saved}");
        let row = f.row(&saved["id"]).await.expect("the note is stored");
        assert_eq!(row.scope, scope);
        assert_eq!(row.scope_ref, scope_ref, "{scope}");
        assert_eq!(row.private_to, private_to, "{scope}");
        assert_eq!(row.author, "human", "{scope}");
    }

    let listed = f.ok(&owner, "list_notes", json!({})).await;
    let notes = listed["notes"].as_array().unwrap();
    assert_eq!(
        notes.len(),
        4,
        "the owner lists their own private note: {listed}"
    );
    for n in notes {
        assert_eq!(n["author"], "human", "{n}");
        assert_eq!(n["private"], n["scope"] == "person", "{n}");
    }
}

/// A project or repository note names its place, in this workspace; text
/// over the limits, an onboarding kind and the agent scope are refused.
#[tokio::test]
async fn a_save_with_a_missing_or_foreign_place_or_bad_text_is_refused() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let with = |scope: &str, key: &str, value: String| {
        let mut args = note(scope, "Somewhere", "Something.");
        args[key] = json!(value);
        args
    };
    let cases = [
        (note("project", "P", "B"), "a project note needs project"),
        (
            note("repository", "R", "B"),
            "a repository note needs repository",
        ),
        (
            with("project", "project", f.foreign_project.to_string()),
            "Project not found",
        ),
        (
            with("repository", "repository", f.foreign_repo.to_string()),
            "Repository not found",
        ),
        (
            note("workspace", &"t".repeat(121), "B"),
            "a title has 1 to 120 characters",
        ),
        (
            note("workspace", "T", &"b".repeat(601)),
            "a body has 1 to 600 characters",
        ),
    ];
    for (args, sentence) in cases {
        let refused = f.refused(&owner, "save_note", args.clone()).await;
        assert!(refused.contains(sentence), "{args}: {refused}");
    }
    for (scope, kind) in [("workspace", "onboarding"), ("agent", "fact")] {
        let args = json!({"scope": scope, "kind": kind, "title": "T", "body": "B"});
        let result = f.call(&owner, "save_note", args.clone()).await;
        let text = result.to_string();
        assert!(
            result["isError"] == true || result["rpc_error"].is_object(),
            "{args}: {result}"
        );
        assert!(
            !text.contains(NO_TOOL),
            "save_note is a person tool: {text}"
        );
    }
    assert_eq!(f.notes().await, 0, "nothing refused was saved");
}

/// The same note saved twice is `already_saved`: one row, the first one's id.
#[tokio::test]
async fn the_same_note_again_is_already_saved() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let args = note("workspace", "Install jj first", "The mirror needs jj.");
    let first = f.ok(&owner, "save_note", args.clone()).await;
    let again = f.ok(&owner, "save_note", args).await;
    assert_eq!(again["outcome"], "already_saved", "{again}");
    assert_eq!(again["id"], first["id"]);
    assert_eq!(again["replaced"], Value::Null);
    assert_eq!(f.notes().await, 1);
}

/// Done when 3 (the store's half): `replaces`, and a near-duplicate with a
/// changed body, each leave one live note, the old one pointing at the new.
#[tokio::test]
async fn replaces_and_a_changed_near_duplicate_leave_one_live_note() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let first = f
        .ok(
            &owner,
            "save_note",
            note("workspace", "Reviews are short", "Under a page."),
        )
        .await;
    let mut args = note("workspace", "Reviews fit one screen", "No scrolling.");
    args["replaces"] = first["id"].clone();
    let second = f.ok(&owner, "save_note", args).await;
    assert_eq!(second["outcome"], "replaced", "{second}");
    assert_eq!(second["replaced"], first["id"]);
    let old = f.row(&first["id"]).await.unwrap();
    assert_eq!(
        old.replaced_by.map(|id| id.to_string()),
        second["id"].as_str().map(str::to_string)
    );

    let third = f
        .ok(
            &owner,
            "save_note",
            note("workspace", "Reviews fit one screen", "No scrolling, ever."),
        )
        .await;
    assert_eq!(third["outcome"], "replaced", "{third}");
    assert_eq!(third["replaced"], second["id"]);
    assert_eq!(f.live_titled("Reviews fit one screen").await, 1);
    assert_eq!(f.live_titled("Reviews are short").await, 0);
    let live = f.ok(&owner, "list_notes", json!({})).await;
    assert_eq!(live["notes"].as_array().unwrap().len(), 1, "{live}");
}

/// `replaces` must name a live note of the same place the caller can see.
#[tokio::test]
async fn replaces_naming_another_place_or_a_dead_note_is_refused() {
    let f = fixture().await;
    let (owner, member) = (f.person(f.owner).await, f.person(f.member).await);
    let shared = f
        .ok(&owner, "save_note", note("workspace", "Shared", "Body."))
        .await;
    let private = f.private_note().await;
    let replaced = f
        .ok(&owner, "save_note", note("workspace", "Old", "One."))
        .await;
    let mut newer = note("workspace", "Newer", "Two.");
    newer["replaces"] = replaced["id"].clone();
    f.ok(&owner, "save_note", newer).await;
    let archived = f
        .ok(&owner, "save_note", note("workspace", "Gone", "Three."))
        .await;
    f.ok(&owner, "archive_note", json!({"id": archived["id"]}))
        .await;

    let cases = [
        (&owner, "project", shared["id"].clone()),
        (&owner, "workspace", private.clone()),
        (&owner, "workspace", replaced["id"].clone()),
        (&owner, "workspace", archived["id"].clone()),
        (&member, "person", private.clone()),
    ];
    for (bearer, scope, id) in cases {
        let mut args = note(scope, "A replacement", "New.");
        if scope == "project" {
            args["project"] = json!(f.project.to_string());
        }
        args["replaces"] = id.clone();
        let refused = f.refused(bearer, "save_note", args).await;
        let sentence = format!(
            "replaces must name a live note in the same place: {}",
            id.as_str().unwrap()
        );
        assert!(refused.contains(&sentence), "{refused}");
    }
    assert_eq!(f.live_titled("A replacement").await, 0);
    let still = f.row(&private).await.unwrap();
    assert_eq!(
        still.replaced_by, None,
        "another's private note is untouched"
    );
}

/// `forget_note` deletes a note for good; an unknown id is "no such note".
#[tokio::test]
async fn forget_note_deletes_the_note() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let saved = f
        .ok(
            &owner,
            "save_note",
            note("workspace", "Short lived", "Gone soon."),
        )
        .await;
    let forgotten = f
        .ok(&owner, "forget_note", json!({"id": saved["id"]}))
        .await;
    assert_eq!(forgotten, json!({"id": saved["id"], "forgotten": true}));
    assert!(f.row(&saved["id"]).await.is_none());
    let unknown = Uuid::now_v7();
    let refused = f
        .refused(&owner, "forget_note", json!({"id": unknown.to_string()}))
        .await;
    assert_eq!(refused, format!("no such note: {unknown}"));
}

/// A person calling the tool has no cap: four saves in a row all land.
#[tokio::test]
async fn a_person_has_no_cap_on_saves() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    for title in ["One", "Two", "Three", "Four"] {
        let saved = f
            .ok(
                &owner,
                "save_note",
                note("workspace", title, &format!("{title} body")),
            )
            .await;
        assert_eq!(saved["outcome"], "added", "{saved}");
    }
    assert_eq!(f.notes().await, 4);
}

// --- Nobody else sees a private note ----------------------------------------------

/// Done when 4 (MCP): another member cannot list, archive or forget the
/// owner's private note; the owner still can list it.
#[tokio::test]
async fn another_member_cannot_reach_a_private_note_through_the_tools() {
    let f = fixture().await;
    let id = f.private_note().await;
    let (owner, member) = (f.person(f.owner).await, f.person(f.member).await);
    assert!(f
        .listed(&owner)
        .await
        .contains(&"Answer me in short sentences".into()));
    assert!(
        f.listed(&member).await.is_empty(),
        "the member lists nothing"
    );
    let person = f
        .ok(&member, "list_notes", json!({"scope": "person"}))
        .await;
    assert_eq!(person["notes"], json!([]), "{person}");

    let missing = format!("no such note: {}", id.as_str().unwrap());
    let archive = f.refused(&member, "archive_note", json!({"id": id})).await;
    assert_eq!(archive, missing);
    let forget = f.refused(&member, "forget_note", json!({"id": id})).await;
    assert_eq!(forget, missing);
    let row = f.row(&id).await.expect("the note is still there");
    assert_eq!(row.archived_at, None);
}

/// Done when 4 (runs): neither a run's index nor `search_notes` carries a
/// private note, while a shared note of the same words is in both.
#[tokio::test]
async fn no_runs_index_or_search_carries_a_private_note() {
    let f = fixture().await;
    f.private_note().await;
    let owner = f.person(f.owner).await;
    f.ok(
        &owner,
        "save_note",
        note(
            "workspace",
            "Short sentences in docs",
            "Docs use short sentences.",
        ),
    )
    .await;
    let (token, spec) = f.run_spec().await;
    let spec = spec.to_string();
    assert!(
        spec.contains("Short sentences in docs"),
        "the shared note is in reach"
    );
    assert!(
        !spec.contains("Answer me in short sentences"),
        "a private note is never in a run's index"
    );
    let found = f
        .ok(&token, "search_notes", json!({"query": "short sentences"}))
        .await;
    let titles: Vec<&str> = found["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Short sentences in docs"], "{found}");
}

/// An agent's `person:<name>` note stays public, even when the name is a
/// user id, and does not take the place of a private note.
#[tokio::test]
async fn an_agents_person_note_stays_public() {
    let f = fixture().await;
    let id = f.private_note().await;
    let (token, _) = f.run_spec().await;
    f.ok(
        &token,
        "save_note",
        json!({"scope": format!("person:{}", f.owner), "kind": "preference",
               "title": "Answer me in short sentences",
               "body": "Rosa reads replies on a phone."}),
    )
    .await;
    let private = f.row(&id).await.unwrap();
    assert_eq!(
        private.replaced_by, None,
        "the private note is not its twin"
    );
    let shared: Option<Uuid> = sqlx::query_scalar(
        "select private_to from memories where author <> 'human' and scope = 'person'",
    )
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(shared, None, "an agent's person note is public");
    let member = f.person(f.member).await;
    assert_eq!(f.listed(&member).await, ["Answer me in short sentences"]);
}

/// Done when 4 (GraphQL): `memories` lists a private note for its owner
/// only, and `updateMemory`, `archiveMemory` and `forgetMemory` by another
/// member answer `no such memory: {id}`, the words for an id that does not
/// exist, and change nothing.
#[tokio::test]
async fn another_member_cannot_list_edit_archive_or_forget_it_in_the_app() {
    let f = fixture().await;
    let id = f.private_note().await;
    let id = id.as_str().unwrap();
    let list = format!(
        r#"{{ memories(workspaceId: "{}") {{ id title }} }}"#,
        f.workspace
    );
    let mine = f.gql_as(f.owner, &list).await.unwrap();
    assert_eq!(mine["memories"].as_array().unwrap().len(), 1, "{mine}");
    assert_eq!(mine["memories"][0]["id"], id);
    let theirs = f.gql_as(f.member, &list).await.unwrap();
    assert_eq!(theirs["memories"], json!([]), "{theirs}");
    let scoped = format!(
        r#"{{ memories(workspaceId: "{}", scope: "person") {{ id }} }}"#,
        f.workspace
    );
    assert_eq!(
        f.gql_as(f.member, &scoped).await.unwrap()["memories"],
        json!([])
    );

    for mutation in [
        format!(r#"mutation {{ updateMemory(id: "{id}", title: "Taken over") {{ id }} }}"#),
        format!(r#"mutation {{ archiveMemory(id: "{id}", archived: true) {{ id }} }}"#),
        format!(r#"mutation {{ forgetMemory(id: "{id}") }}"#),
    ] {
        let answer = f.gql_as(f.member, &mutation).await;
        assert_eq!(answer, Err(format!("no such memory: {id}")), "{mutation}");
    }
    let row = f.row(&json!(id)).await.expect("not forgotten");
    assert_eq!(row.title, "Answer me in short sentences");
    assert_eq!(row.archived_at, None);
    let edit = format!(
        r#"mutation {{ updateMemory(id: "{id}", title: "Answer me briefly") {{ title }} }}"#
    );
    let own = f.gql_as(f.owner, &edit).await.unwrap();
    assert_eq!(
        own["updateMemory"]["title"], "Answer me briefly",
        "the owner still can"
    );
}

// --- Lumi saves -------------------------------------------------------------------

/// Done when 1 and 2: Lumi's note has author `lumi`, the reply lists it as
/// "Remembered: <title>" with Undo, and `undoLumiAction` deletes it.
#[tokio::test]
async fn lumis_note_is_listed_as_remembered_and_undo_deletes_it() {
    let f = fixture().await;
    let job = f.asked().await;
    let saved = f
        .ok(
            &job.token,
            "save_note",
            note("person", "Call me Rosa", "Not Ms Park."),
        )
        .await;
    assert_eq!(saved["outcome"], "added", "{saved}");
    let row = f.row(&saved["id"]).await.unwrap();
    assert_eq!(row.author, "lumi");
    assert_eq!(row.private_to, Some(f.owner), "private to the asker");
    let call = f.newest_lumi_call("save_note").await;
    f.complete(job.id).await;

    let actions = f.actions().await;
    let action = actions
        .iter()
        .find(|a| a["id"] == call.to_string())
        .unwrap_or_else(|| panic!("the save is an action of the reply: {actions:?}"));
    assert_eq!(action["text"], "Remembered: Call me Rosa", "{action}");
    assert_eq!(action["state"], "done");
    assert_eq!(action["undo"], "available");

    let undone = f.undo(call).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(undone["undo"], "undone", "{undone}");
    assert!(f.row(&saved["id"]).await.is_none(), "Undo deleted the note");
}

/// Done when 3 (Undo): after Lumi replaces a note, by `replaces` or as a
/// near-duplicate, Undo brings the old note back as it was.
#[tokio::test]
async fn undo_of_a_replace_brings_the_old_note_back() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let old = f
        .ok(
            &owner,
            "save_note",
            note("workspace", "Ship on Fridays", "After the demo."),
        )
        .await;
    let before = f.row(&old["id"]).await.unwrap();
    let job = f.asked().await;
    let mut by_name = note("workspace", "Ship on Thursdays", "Before the demo.");
    by_name["replaces"] = old["id"].clone();
    let named = f.ok(&job.token, "save_note", by_name).await;
    assert_eq!(named["outcome"], "replaced", "{named}");
    let named_call = f.newest_lumi_call("save_note").await;
    let twin = f
        .ok(
            &job.token,
            "save_note",
            note("workspace", "Ship on Thursdays", "Before the demo, always."),
        )
        .await;
    assert_eq!(twin["outcome"], "replaced", "{twin}");
    assert_eq!(twin["replaced"], named["id"]);
    let twin_call = f.newest_lumi_call("save_note").await;
    assert_eq!(f.live_titled("Ship on Thursdays").await, 1);
    assert_eq!(f.live_titled("Ship on Fridays").await, 0);
    f.complete(job.id).await;

    f.undo(twin_call).await.unwrap();
    assert!(f.row(&twin["id"]).await.is_none());
    assert_eq!(f.row(&named["id"]).await.unwrap().replaced_by, None);
    f.undo(named_call).await.unwrap();
    let after = f.row(&old["id"]).await.unwrap();
    assert_eq!(after.replaced_by, None, "the old note is live again");
    assert_eq!(after.body, before.body);
    assert_eq!(
        after.updated_at, before.updated_at,
        "untouched by the replace"
    );
    assert_eq!(f.live_titled("Ship on Fridays").await, 1);
}

/// An `already_saved` answer wrote nothing, so it offers no Undo.
#[tokio::test]
async fn an_already_saved_answer_offers_no_undo() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let args = note("workspace", "Install jj first", "The mirror needs jj.");
    f.ok(&owner, "save_note", args.clone()).await;
    let job = f.asked().await;
    let again = f.ok(&job.token, "save_note", args).await;
    assert_eq!(again["outcome"], "already_saved", "{again}");
    let call = f.newest_lumi_call("save_note").await;
    f.complete(job.id).await;
    let actions = f.actions().await;
    let action = actions
        .iter()
        .find(|a| a["id"] == call.to_string())
        .unwrap();
    assert_eq!(action["undo"], "none", "{action}");
}

/// Done when 5 (the cap): a fourth save in one answer is refused with the
/// cap's sentence and saves nothing; a new answer may save again.
#[tokio::test]
async fn a_fourth_save_in_one_answer_is_refused() {
    let f = fixture().await;
    let job = f.asked().await;
    for title in ["One", "Two", "Three"] {
        f.ok(
            &job.token,
            "save_note",
            note("workspace", title, &format!("{title} body")),
        )
        .await;
    }
    let refused = f
        .refused(
            &job.token,
            "save_note",
            note("workspace", "Four", "Four body"),
        )
        .await;
    assert_eq!(refused, CAP);
    assert_eq!(f.notes().await, 3);
    f.complete(job.id).await;

    let next = f.asked().await;
    f.ok(
        &next.token,
        "save_note",
        note("workspace", "Four", "Four body"),
    )
    .await;
    assert_eq!(f.notes().await, 4, "the cap is per answer");
}

/// Lumi forgets a note when asked; `forget_note` offers no Undo.
#[tokio::test]
async fn lumi_forgets_a_note_with_no_undo() {
    let f = fixture().await;
    let owner = f.person(f.owner).await;
    let saved = f
        .ok(
            &owner,
            "save_note",
            note("workspace", "Old habit", "Gone now."),
        )
        .await;
    let job = f.asked().await;
    f.ok(&job.token, "forget_note", json!({"id": saved["id"]}))
        .await;
    let call = f.newest_lumi_call("forget_note").await;
    f.complete(job.id).await;
    assert!(f.row(&saved["id"]).await.is_none());
    let actions = f.actions().await;
    let action = actions
        .iter()
        .find(|a| a["id"] == call.to_string())
        .unwrap();
    assert_eq!(action["text"], "Forgot a note", "{action}");
    assert_ne!(action["undo"], "available", "{action}");
}
