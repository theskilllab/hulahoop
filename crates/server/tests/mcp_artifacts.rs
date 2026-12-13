//! Acceptance tests for the person tools `list_artifacts` and `read_artifact`,
//! through `/mcp`, for a person's token and for a Lumi token.
//!
//! What these tests fix (the task's "Contracts" and the plan's decisions):
//! - A milestone's, a project's (only its own) and a task's artifacts are
//!   listed oldest first with title, kind, `text_size` and their files.
//! - A document, a text file and a file inside a zip come back as text; a
//!   long text in 64 KiB pieces whose `next_offset` chain rebuilds it.
//! - A file that cannot be read answers `{"unread": <reason>}`.
//! - Anything outside the caller's workspaces is "no such …".
//! - Nothing is added or copied: the artifact rows stay as they were.
//!
//! The zips are written by hand here (stored, no compression) so the test
//! needs no zip crate; their content is invented.

use async_graphql::Request;
use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::{self, CurrentUser};
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use hulahoop_server::services::ArtifactService;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-artifact-tools";
const LUMI_MODEL: &str = "opencode-go/model-x";
/// The largest text one call returns.
const PIECE: usize = 64 * 1024;
/// `COPY_LIMIT_BYTES`: 10 MiB.
const LIMIT: usize = 10 * 1024 * 1024;

const NOTES: &str = "Ship on Friday.\nTell the café.\n";
const BRIEF: &str = "The brief: a small, quiet tool.\n";
const PLAN: &str = "# Plan\n\nRead the brief first.\n";
const README: &str = "# Prototype\n\nOpen index.html.\n";

/// The caller's workspace with a project, a milestone of that project and a
/// task, each keeping artifacts; a second workspace the caller is in and that
/// keeps nothing; a third the caller is not in.
struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    project: Uuid,
    milestone: Uuid,
    /// TSK-1.
    task: Uuid,
    /// "Second": the caller is a member; nothing in it.
    second: Uuid,
    own: Own,
    foreign: Foreign,
}

/// The artifacts of the caller's workspace, oldest first within each owner.
struct Own {
    /// The milestone's: a "notes" document, then a text file.
    notes: Uuid,
    checklist: Uuid,
    /// The project's own: a text file, a zip, an image.
    brief: Uuid,
    prototype: Uuid,
    logo: Uuid,
    /// The task's: a "plan" document.
    plan: Uuid,
}

/// The workspace the caller is not a member of.
struct Foreign {
    workspace: Uuid,
    project: Uuid,
    milestone: Uuid,
    /// A document on the milestone.
    artifact: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// --- A zip, written by hand -------------------------------------------------

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// A zip archive of stored (uncompressed) entries; a name ending in `/` is a
/// directory.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let (crc, size) = (crc32(data), data.len() as u32);
        let common = |buf: &mut Vec<u8>| {
            buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
            buf.extend_from_slice(&0u16.to_le_bytes()); // flags
            buf.extend_from_slice(&0u16.to_le_bytes()); // stored
            buf.extend_from_slice(&0u16.to_le_bytes()); // time
            buf.extend_from_slice(&0x21u16.to_le_bytes()); // 1980-01-01
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes()); // extra
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        common(&mut central);
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        let external: u32 = if name.ends_with('/') { 0x10 } else { 0 };
        central.extend_from_slice(&external.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let (start, length) = (out.len() as u32, central.len() as u32);
    out.extend_from_slice(&central);
    let count = entries.len() as u16;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// A PNG's signature and a little more: not text by any rule.
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D,
];

fn prototype_zip() -> Vec<u8> {
    zip_of(&[
        ("docs/", b""),
        ("docs/readme.md", README.as_bytes()),
        ("img/shot.png", PNG),
    ])
}

/// About 200 KiB of text with two- and three-byte characters throughout.
fn long_text() -> String {
    let line = "Grüße aus 東京 — line of the long file.\n";
    line.repeat(200 * 1024 / line.len() + 1)
}

// --- Seeding --------------------------------------------------------------------

async fn seed_workspace(db: &Db, name: &str, slug: &str, prefix: &str) -> Uuid {
    let id = Uuid::now_v7();
    // Newer than the seeded one, which stays the primary workspace.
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
    project
}

async fn seed_milestone(db: &Db, workspace: Uuid, project: Uuid, title: &str) -> Uuid {
    let id = Uuid::now_v7();
    let then = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    sqlx::query("insert into milestones (id, workspace_id, project_id, title, status, target_date, created_at, updated_at) values (?,?,?,?,'open','2027-01-31',?,?)")
        .bind(id).bind(workspace).bind(project).bind(title).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    id
}

async fn seed_task(db: &Db, workspace: Uuid, project: Uuid, key: &str) -> Uuid {
    let id = Uuid::now_v7();
    let number: i64 = key.rsplit('-').next().unwrap().parse().unwrap();
    let then = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,null,?,?,?,'The body.','todo',?,?)")
        .bind(id).bind(workspace).bind(project).bind(key).bind(number)
        .bind(format!("Task {key}")).bind(&then).bind(&then)
        .execute(&db.pool).await.unwrap();
    id
}

async fn document(
    db: &Db,
    workspace: Uuid,
    title: &str,
    kind: &str,
    content: &str,
    task: Option<Uuid>,
    milestone: Option<Uuid>,
) -> Uuid {
    ArtifactService::new(db)
        .create_document(
            workspace,
            title.into(),
            kind.into(),
            content.into(),
            task,
            milestone,
            "Rosa Park".into(),
            false,
        )
        .await
        .unwrap()
        .id
}

#[allow(clippy::too_many_arguments)]
/// A file artifact: owned by the milestone when one is given, else by the
/// project alone.
async fn file(
    db: &Db,
    workspace: Uuid,
    project: Uuid,
    milestone: Option<Uuid>,
    title: &str,
    filename: &str,
    mime: &str,
    bytes: &[u8],
) -> Uuid {
    ArtifactService::new(db)
        .store(
            workspace,
            Some(project),
            milestone,
            None,
            title.into(),
            filename.into(),
            Some(mime.into()),
            bytes,
        )
        .await
        .unwrap()
        .id
}

async fn seed_own(db: &Db, workspace: Uuid, project: Uuid, milestone: Uuid, task: Uuid) -> Own {
    let notes = document(
        db,
        workspace,
        "Launch notes",
        "notes",
        NOTES,
        None,
        Some(milestone),
    )
    .await;
    let checklist = file(
        db,
        workspace,
        project,
        Some(milestone),
        "Checklist",
        "checklist.txt",
        "text/plain",
        b"- [ ] tag\n",
    )
    .await;
    let brief = file(
        db,
        workspace,
        project,
        None,
        "Design brief",
        "brief.txt",
        "text/plain",
        BRIEF.as_bytes(),
    )
    .await;
    let prototype = file(
        db,
        workspace,
        project,
        None,
        "Prototype",
        "prototype.zip",
        "application/zip",
        &prototype_zip(),
    )
    .await;
    let logo = file(
        db,
        workspace,
        project,
        None,
        "Logo",
        "logo.png",
        "image/png",
        PNG,
    )
    .await;
    let plan = document(db, workspace, "Plan", "plan", PLAN, Some(task), None).await;
    Own {
        notes,
        checklist,
        brief,
        prototype,
        logo,
        plan,
    }
}

async fn seed_foreign(db: &Db) -> Foreign {
    let workspace = seed_workspace(db, "Elsewhere", "elsewhere", "ELS").await;
    let project = seed_project(db, workspace, "Hidden", "ELS").await;
    let milestone = seed_milestone(db, workspace, project, "Hidden milestone").await;
    seed_task(db, workspace, project, "ELS-1").await;
    let artifact = document(
        db,
        workspace,
        "Hidden spec",
        "spec",
        "Secret.",
        None,
        Some(milestone),
    )
    .await;
    Foreign {
        workspace,
        project,
        milestone,
        artifact,
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-mcp-artifacts-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner: Uuid = sqlx::query_scalar("select user_id from workspace_members limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let project = seed_project(&db, workspace, "Alpha", "TSK").await;
    let milestone = seed_milestone(&db, workspace, project, "Launch").await;
    let task = seed_task(&db, workspace, project, "TSK-1").await;
    let own = seed_own(&db, workspace, project, milestone, task).await;

    let second = seed_workspace(&db, "Second", "second", "SEC").await;
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(second)
    .bind(owner)
    .execute(&db.pool)
    .await
    .unwrap();
    let foreign = seed_foreign(&db).await;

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
        base,
        engine,
        http: reqwest::Client::new(),
        dir,
        workspace,
        owner,
        project,
        milestone,
        task,
        second,
        own,
        foreign,
    }
}

// --- Calling ----------------------------------------------------------------------

impl Fixture {
    fn db(&self) -> &Db {
        &self.engine.db
    }

    async fn person(&self) -> String {
        auth::create_api_token(self.db(), self.owner, "mcp")
            .await
            .unwrap()
            .1
    }

    /// A Lumi token: a question asked in the caller's workspace, claimed as
    /// the runner claims it.
    async fn lumi(&self) -> String {
        let mutation = format!(
            r#"mutation {{ askLumi(workspaceId: "{}", text: "What does the brief say?") {{ id }} }}"#,
            self.workspace
        );
        let request = Request::new(mutation).data(CurrentUser { id: self.owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        envelope["spec"]["mcp_token"]
            .as_str()
            .unwrap_or_else(|| panic!("no Lumi token: {envelope}"))
            .to_string()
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

    async fn rpc(&self, bearer: &str, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let (status, body) = self.post("/mcp", bearer, body).await;
        assert_eq!(status, 200, "{method}: {body}");
        body
    }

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

    /// A refusal's sentence; a tool the caller is not offered fails the test.
    async fn refused(&self, bearer: &str, tool: &str, arguments: Value) -> String {
        let result = self.call(bearer, tool, arguments.clone()).await;
        if result["rpc_error"].is_object() {
            let message = result["rpc_error"]["message"].as_str().unwrap_or_default();
            assert!(
                !message.contains("there is no tool named") && !message.contains("no person tool"),
                "{tool} is not offered: {message}"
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

    async fn read(&self, bearer: &str, arguments: Value) -> Value {
        self.ok(bearer, "read_artifact", arguments).await
    }

    async fn add_project_file(
        &self,
        title: &str,
        filename: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Uuid {
        file(
            self.db(),
            self.workspace,
            self.project,
            None,
            title,
            filename,
            mime,
            bytes,
        )
        .await
    }

    async fn counts(&self) -> (i64, i64) {
        let artifacts = sqlx::query_scalar("select count(*) from artifacts")
            .fetch_one(&self.db().pool)
            .await
            .unwrap();
        let files = sqlx::query_scalar("select count(*) from artifact_files")
            .fetch_one(&self.db().pool)
            .await
            .unwrap();
        (artifacts, files)
    }
}

fn titles(listed: &Value) -> Vec<&str> {
    listed["artifacts"]
        .as_array()
        .unwrap_or_else(|| panic!("no artifacts: {listed}"))
        .iter()
        .map(|a| a["title"].as_str().unwrap())
        .collect()
}

fn id(value: Uuid) -> String {
    value.to_string()
}

// --- Listing ------------------------------------------------------------------------

#[tokio::test]
async fn a_milestones_artifacts_are_listed_with_their_kind_and_sizes() {
    let f = fixture().await;
    let token = f.person().await;
    let listed = f
        .ok(
            &token,
            "list_artifacts",
            json!({"milestone": id(f.milestone)}),
        )
        .await;
    assert_eq!(titles(&listed), ["Launch notes", "Checklist"], "{listed}");
    let notes = &listed["artifacts"][0];
    assert_eq!(notes["id"], id(f.own.notes));
    assert_eq!(notes["kind"], "notes");
    assert_eq!(notes["text_size"], NOTES.len());
    assert_eq!(notes["files"], json!([]));
    assert!(notes["updated_at"].is_string(), "{notes}");
    let checklist = &listed["artifacts"][1];
    assert_eq!(checklist["id"], id(f.own.checklist));
    assert_eq!(checklist["kind"], "file");
    assert_eq!(checklist["text_size"], 0);
    let files = checklist["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{checklist}");
    assert_eq!(files[0]["filename"], "checklist.txt");
    assert_eq!(files[0]["mime"], "text/plain");
    assert_eq!(files[0]["size"], 10);
    assert_eq!(files[0]["zip"], false);
    assert!(files[0]["id"].is_string(), "{checklist}");
}

#[tokio::test]
async fn a_projects_own_artifacts_are_listed_without_its_milestones_or_tasks() {
    let f = fixture().await;
    let token = f.person().await;
    let listed = f
        .ok(&token, "list_artifacts", json!({"project": id(f.project)}))
        .await;
    assert_eq!(
        titles(&listed),
        ["Design brief", "Prototype", "Logo"],
        "{listed}"
    );
    let ids: Vec<&Value> = listed["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| &a["id"])
        .collect();
    assert_eq!(
        ids,
        [
            &json!(id(f.own.brief)),
            &json!(id(f.own.prototype)),
            &json!(id(f.own.logo))
        ]
    );
    let prototype = &listed["artifacts"][1]["files"][0];
    assert_eq!(prototype["filename"], "prototype.zip");
    assert_eq!(prototype["size"], prototype_zip().len());
    assert_eq!(prototype["zip"], true, "{prototype}");
    assert_eq!(listed["artifacts"][2]["files"][0]["mime"], "image/png");
}

#[tokio::test]
async fn a_tasks_artifacts_are_listed_by_its_key() {
    let f = fixture().await;
    let token = f.person().await;
    let listed = f
        .ok(&token, "list_artifacts", json!({"task": "TSK-1"}))
        .await;
    assert_eq!(titles(&listed), ["Plan"], "{listed}");
    assert_eq!(listed["artifacts"][0]["id"], id(f.own.plan));
    assert_eq!(listed["artifacts"][0]["kind"], "plan");
    assert_eq!(listed["artifacts"][0]["text_size"], PLAN.len());
}

#[tokio::test]
async fn a_listing_names_exactly_one_owner() {
    let f = fixture().await;
    let token = f.person().await;
    for arguments in [
        json!({}),
        json!({"milestone": id(f.milestone), "project": id(f.project)}),
        json!({"project": id(f.project), "task": "TSK-1"}),
    ] {
        let refusal = f.refused(&token, "list_artifacts", arguments.clone()).await;
        assert!(
            refusal.contains("name one of milestone, project or task"),
            "{arguments}: {refusal}"
        );
    }
}

// --- Reading text ---------------------------------------------------------------

#[tokio::test]
async fn a_documents_text_is_read() {
    let f = fixture().await;
    let token = f.person().await;
    let read = f.read(&token, json!({"artifact": id(f.own.notes)})).await;
    assert_eq!(read["artifact"], id(f.own.notes));
    assert_eq!(read["title"], "Launch notes");
    assert_eq!(read["text"], NOTES);
    assert_eq!(read["offset"], 0);
    assert_eq!(read["next_offset"], Value::Null);
    assert_eq!(read["remaining"], 0);
}

#[tokio::test]
async fn a_text_file_is_read_as_the_artifacts_only_file_or_by_its_id() {
    let f = fixture().await;
    let token = f.person().await;
    let read = f.read(&token, json!({"artifact": id(f.own.brief)})).await;
    assert_eq!(read["artifact"], id(f.own.brief));
    assert_eq!(read["title"], "Design brief");
    assert_eq!(read["filename"], "brief.txt");
    assert_eq!(read["mime"], "text/plain");
    assert_eq!(read["size"], BRIEF.len());
    assert_eq!(read["text"], BRIEF);
    assert_eq!(read["next_offset"], Value::Null);
    let file = read["file"]
        .as_str()
        .expect("a file's result names it")
        .to_string();
    let again = f
        .read(&token, json!({"artifact": id(f.own.brief), "file": file}))
        .await;
    assert_eq!(again["text"], BRIEF);
}

#[tokio::test]
async fn a_long_text_file_comes_back_in_pieces_that_rebuild_it() {
    let f = fixture().await;
    let token = f.person().await;
    let text = long_text();
    assert!(text.len() >= 200 * 1024);
    let long = f
        .add_project_file("Long", "long.txt", "text/plain", text.as_bytes())
        .await;
    let (mut rebuilt, mut offset, mut pieces) = (String::new(), 0usize, 0);
    loop {
        let read = f
            .read(&token, json!({"artifact": id(long), "offset": offset}))
            .await;
        let piece = read["text"].as_str().unwrap();
        assert!(piece.len() <= PIECE, "a piece of {} bytes", piece.len());
        assert_eq!(read["offset"], offset);
        rebuilt.push_str(piece);
        pieces += 1;
        let remaining = read["remaining"].as_u64().unwrap() as usize;
        assert_eq!(remaining, text.len() - rebuilt.len(), "at piece {pieces}");
        match read["next_offset"].as_u64() {
            Some(next) => {
                assert!(remaining > 0);
                assert_eq!(next as usize, rebuilt.len());
                offset = next as usize;
            }
            None => {
                assert_eq!(remaining, 0);
                break;
            }
        }
        assert!(pieces < 10, "the chain does not end");
    }
    assert!(pieces >= 4, "200 KiB in {pieces} pieces");
    assert_eq!(rebuilt, text);
}

#[tokio::test]
async fn an_offset_inside_a_character_past_the_end_or_negative_is_refused() {
    let f = fixture().await;
    let token = f.person().await;
    let inside = NOTES.find('é').unwrap() + 1;
    let cases = [
        (json!(inside), "inside a character"),
        (json!(NOTES.len() + 1), "past the end"),
        (json!(-1), "cannot be negative"),
    ];
    for (offset, says) in cases {
        let refusal = f
            .refused(
                &token,
                "read_artifact",
                json!({"artifact": id(f.own.notes), "offset": offset}),
            )
            .await;
        assert!(refusal.contains(says), "offset {offset}: {refusal}");
    }
    let end = f
        .read(
            &token,
            json!({"artifact": id(f.own.notes), "offset": NOTES.len()}),
        )
        .await;
    assert_eq!(
        (&end["text"], &end["next_offset"], &end["remaining"]),
        (&json!(""), &Value::Null, &json!(0))
    );
}

// --- Not readable ------------------------------------------------------------------

#[tokio::test]
async fn an_image_answers_unread_with_its_type() {
    let f = fixture().await;
    let token = f.person().await;
    let read = f.read(&token, json!({"artifact": id(f.own.logo)})).await;
    assert_eq!(read["unread"], "not text (image/png)", "{read}");
    assert_eq!(read["filename"], "logo.png");
    assert!(read.get("text").is_none(), "{read}");
}

#[tokio::test]
async fn a_text_file_over_ten_megabytes_answers_unread() {
    let f = fixture().await;
    let token = f.person().await;
    let big = vec![b'a'; LIMIT + 1];
    let huge = f
        .add_project_file("Huge", "huge.txt", "text/plain", &big)
        .await;
    let read = f.read(&token, json!({"artifact": id(huge)})).await;
    let reason = read["unread"].as_str().unwrap_or_else(|| panic!("{read}"));
    assert!(reason.starts_with("over the 10 MB limit"), "{reason}");
    assert!(read.get("text").is_none());
}

#[tokio::test]
async fn bytes_that_are_not_utf8_answer_unread() {
    let f = fixture().await;
    let token = f.person().await;
    let bad = f
        .add_project_file("Bad", "bad.txt", "text/plain", &[b'o', b'k', 0xFF, 0xFE])
        .await;
    let read = f.read(&token, json!({"artifact": id(bad)})).await;
    assert_eq!(read["unread"], "not valid UTF-8", "{read}");
}

// --- Choosing the file ----------------------------------------------------------

#[tokio::test]
async fn several_files_and_no_text_need_a_file_and_a_strangers_file_is_refused() {
    let f = fixture().await;
    let token = f.person().await;
    ArtifactService::new(f.db())
        .add_file(
            f.own.brief,
            "second.txt".into(),
            Some("text/plain".into()),
            b"two",
        )
        .await
        .unwrap();
    let refusal = f
        .refused(
            &token,
            "read_artifact",
            json!({"artifact": id(f.own.brief)}),
        )
        .await;
    assert!(
        refusal.contains("this artifact holds 2 files; pass one as file"),
        "{refusal}"
    );
    let logo_file = ArtifactService::new(f.db())
        .files(f.own.logo)
        .await
        .unwrap()[0]
        .id;
    let refusal = f
        .refused(
            &token,
            "read_artifact",
            json!({"artifact": id(f.own.brief), "file": id(logo_file)}),
        )
        .await;
    assert!(
        refusal.contains("no such file in this artifact"),
        "{refusal}"
    );
}

// --- Zips --------------------------------------------------------------------------

#[tokio::test]
async fn a_zip_gives_its_entries_without_directories() {
    let f = fixture().await;
    let token = f.person().await;
    let read = f
        .read(&token, json!({"artifact": id(f.own.prototype)}))
        .await;
    assert_eq!(read["filename"], "prototype.zip");
    assert_eq!(read["mime"], "application/zip");
    assert_eq!(
        read["entries"],
        json!([
            {"path": "docs/readme.md", "size": README.len()},
            {"path": "img/shot.png", "size": PNG.len()},
        ]),
        "{read}"
    );
    assert_eq!(read["entries_left_out"], 0);
}

#[tokio::test]
async fn one_entry_of_a_zip_is_read_as_text() {
    let f = fixture().await;
    let token = f.person().await;
    let read = f
        .read(
            &token,
            json!({"artifact": id(f.own.prototype), "entry": "docs/readme.md"}),
        )
        .await;
    assert_eq!(read["text"], README, "{read}");
    assert_eq!(read["filename"], "prototype.zip");
    assert_eq!(read["next_offset"], Value::Null);
    assert_eq!(read["remaining"], 0);
}

#[tokio::test]
async fn a_binary_entry_answers_unread_and_a_missing_one_is_refused() {
    let f = fixture().await;
    let token = f.person().await;
    let read = f
        .read(
            &token,
            json!({"artifact": id(f.own.prototype), "entry": "img/shot.png"}),
        )
        .await;
    assert_eq!(read["unread"], "not text (shot.png)", "{read}");
    let refusal = f
        .refused(
            &token,
            "read_artifact",
            json!({"artifact": id(f.own.prototype), "entry": "nope.md"}),
        )
        .await;
    assert!(
        refusal.contains("no such entry in prototype.zip: nope.md"),
        "{refusal}"
    );
    let refusal = f
        .refused(
            &token,
            "read_artifact",
            json!({"artifact": id(f.own.brief), "entry": "docs/readme.md"}),
        )
        .await;
    assert!(
        refusal.contains("brief.txt is not a zip; leave entry out"),
        "{refusal}"
    );
}

#[tokio::test]
async fn an_entry_over_ten_megabytes_answers_unread() {
    let f = fixture().await;
    let token = f.person().await;
    let big = vec![b'a'; LIMIT + 1];
    let archive = zip_of(&[("big.txt", &big), ("small.txt", b"small")]);
    let zipped = f
        .add_project_file("Big zip", "big.zip", "application/zip", &archive)
        .await;
    let read = f
        .read(&token, json!({"artifact": id(zipped), "entry": "big.txt"}))
        .await;
    let reason = read["unread"].as_str().unwrap_or_else(|| panic!("{read}"));
    assert!(reason.starts_with("over the 10 MB limit"), "{reason}");
    let small = f
        .read(
            &token,
            json!({"artifact": id(zipped), "entry": "small.txt"}),
        )
        .await;
    assert_eq!(small["text"], "small");
}

#[tokio::test]
async fn a_listing_over_five_hundred_entries_counts_the_rest() {
    let f = fixture().await;
    let token = f.person().await;
    let names: Vec<String> = (0..501).map(|n| format!("notes/{n:03}.txt")).collect();
    let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    // A name ending .zip is a zip whatever its mime says.
    let many = f
        .add_project_file(
            "Many",
            "many.ZIP",
            "application/octet-stream",
            &zip_of(&entries),
        )
        .await;
    let read = f.read(&token, json!({"artifact": id(many)})).await;
    let listed = read["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("{read}"));
    assert_eq!(listed.len(), 500);
    assert_eq!(listed[0]["path"], "notes/000.txt");
    assert_eq!(listed[499]["path"], "notes/499.txt");
    assert_eq!(read["entries_left_out"], 1);
}

#[tokio::test]
async fn bytes_that_are_not_a_zip_answer_could_not_be_read() {
    let f = fixture().await;
    let token = f.person().await;
    let broken = f
        .add_project_file(
            "Broken",
            "broken.zip",
            "application/zip",
            b"not a zip at all",
        )
        .await;
    let read = f.read(&token, json!({"artifact": id(broken)})).await;
    assert_eq!(read["unread"], "could not be read", "{read}");
}

// --- Other workspaces -------------------------------------------------------------

async fn assert_foreign_refused(f: &Fixture, token: &str) {
    let cases = [
        (
            "list_artifacts",
            json!({"milestone": id(f.foreign.milestone)}),
            "no such milestone",
        ),
        (
            "list_artifacts",
            json!({"project": id(f.foreign.project)}),
            "no such project",
        ),
        ("list_artifacts", json!({"task": "ELS-1"}), "no such task"),
        (
            "read_artifact",
            json!({"artifact": id(f.foreign.artifact)}),
            "no such artifact",
        ),
        (
            "list_artifacts",
            json!({"milestone": id(Uuid::now_v7())}),
            "no such milestone",
        ),
        (
            "read_artifact",
            json!({"artifact": id(Uuid::now_v7())}),
            "no such artifact",
        ),
    ];
    for (tool, arguments, says) in cases {
        let refusal = f.refused(token, tool, arguments.clone()).await;
        assert!(refusal.contains(says), "{tool} {arguments}: {refusal}");
        assert!(!refusal.contains("Secret"), "{refusal}");
        assert!(
            !refusal.contains(&f.foreign.workspace.to_string()),
            "the refusal names the workspace: {refusal}"
        );
    }
}

#[tokio::test]
async fn another_workspaces_milestone_project_and_artifact_are_refused_for_a_person() {
    let f = fixture().await;
    let token = f.person().await;
    assert_foreign_refused(&f, &token).await;
    // `workspace` narrows: the caller's own project is not in "Second".
    let refusal = f
        .refused(
            &token,
            "list_artifacts",
            json!({"project": id(f.project), "workspace": id(f.second)}),
        )
        .await;
    assert!(refusal.contains("no such project"), "{refusal}");
}

#[tokio::test]
async fn another_workspaces_milestone_project_and_artifact_are_refused_for_lumi() {
    let f = fixture().await;
    let token = f.lumi().await;
    assert_foreign_refused(&f, &token).await;
    // Lumi reads its own workspace's artifacts.
    let listed = f
        .ok(&token, "list_artifacts", json!({"project": id(f.project)}))
        .await;
    assert_eq!(titles(&listed), ["Design brief", "Prototype", "Logo"]);
    let read = f.read(&token, json!({"artifact": id(f.own.notes)})).await;
    assert_eq!(read["text"], NOTES);
}

// --- Lumi, the record, nothing copied ------------------------------------------------

#[tokio::test]
async fn lumi_is_offered_both_tools() {
    let f = fixture().await;
    let token = f.lumi().await;
    let body = f.rpc(&token, "tools/list", json!({})).await;
    let names: Vec<&str> = body["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools: {body}"))
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for tool in ["list_artifacts", "read_artifact"] {
        assert!(names.contains(&tool), "Lumi is not offered {tool}");
    }
}

#[tokio::test]
async fn the_calls_are_recorded_with_the_workspace_and_copy_nothing() {
    let f = fixture().await;
    let token = f.person().await;
    let before = f.counts().await;
    f.ok(&token, "list_artifacts", json!({"task": "TSK-1"}))
        .await;
    f.ok(
        &token,
        "list_artifacts",
        json!({"milestone": id(f.milestone)}),
    )
    .await;
    f.read(&token, json!({"artifact": id(f.own.brief)})).await;
    f.read(
        &token,
        json!({"artifact": id(f.own.prototype), "entry": "docs/readme.md"}),
    )
    .await;
    assert_eq!(
        f.counts().await,
        before,
        "a read added or removed an artifact"
    );
    let rows: Vec<(String, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "select tool, workspace_id, issue_id from mcp_calls where tool in ('list_artifacts', 'read_artifact') order by created_at, rowid",
    )
    .fetch_all(&f.db().pool)
    .await
    .unwrap();
    let w = Some(f.workspace);
    assert_eq!(
        rows,
        [
            ("list_artifacts".to_string(), w, Some(f.task)),
            ("list_artifacts".to_string(), w, None),
            ("read_artifact".to_string(), w, None),
            ("read_artifact".to_string(), w, None),
        ]
    );
    // Nothing was written next to the artifacts either.
    let on_disk = fs::read_dir(ArtifactService::new(f.db()).dir(f.own.prototype))
        .unwrap()
        .count();
    assert_eq!(on_disk, 1, "the zip was extracted to disk");
}

// --- The artifact a read names, for an answer's sources --------------------------

/// Each `read_artifact` call in order: who made it, whether it worked, and
/// the artifact it recorded.
async fn reads_recorded(f: &Fixture) -> Vec<(String, bool, Option<Uuid>)> {
    sqlx::query_as(
        "select caller, ok, artifact_id from mcp_calls where tool = 'read_artifact' order by created_at, rowid",
    )
    .fetch_all(&f.db().pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_lumi_read_that_returned_text_or_entries_records_the_artifact() {
    let f = fixture().await;
    let token = f.lumi().await;
    let text = f.read(&token, json!({"artifact": id(f.own.notes)})).await;
    assert_eq!(text["text"], NOTES);
    let listing = f
        .read(&token, json!({"artifact": id(f.own.prototype)}))
        .await;
    assert!(listing["entries"].is_array(), "{listing}");
    assert_eq!(
        reads_recorded(&f).await,
        [
            ("lumi".to_string(), true, Some(f.own.notes)),
            ("lumi".to_string(), true, Some(f.own.prototype)),
        ]
    );
}

#[tokio::test]
async fn a_lumi_read_that_answered_unread_or_was_refused_records_no_artifact() {
    let f = fixture().await;
    let token = f.lumi().await;
    let unread = f.read(&token, json!({"artifact": id(f.own.logo)})).await;
    assert!(unread["unread"].is_string(), "{unread}");
    f.refused(
        &token,
        "read_artifact",
        json!({"artifact": id(f.foreign.artifact)}),
    )
    .await;
    assert_eq!(
        reads_recorded(&f).await,
        [
            ("lumi".to_string(), true, None),
            ("lumi".to_string(), false, None),
        ]
    );
}

#[tokio::test]
async fn a_persons_read_records_the_artifact_and_a_listing_records_none() {
    let f = fixture().await;
    let token = f.person().await;
    f.read(&token, json!({"artifact": id(f.own.brief)})).await;
    f.ok(&token, "list_artifacts", json!({"project": id(f.project)}))
        .await;
    assert_eq!(
        reads_recorded(&f).await,
        [("person".to_string(), true, Some(f.own.brief))]
    );
    let listed: Vec<Option<Uuid>> =
        sqlx::query_scalar("select artifact_id from mcp_calls where tool = 'list_artifacts'")
            .fetch_all(&f.db().pool)
            .await
            .unwrap();
    assert_eq!(listed, [None]);
}
