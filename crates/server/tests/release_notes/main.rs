//! Acceptance tests for written release notes: the workspace's Lumi harness
//! writes a release's notes from its ticked tasks, the server keeps the text
//! beside the draft, and a person's edits always win.
//!
//! The writer is faked: a test claims the queued `lumi` job as the runner
//! does, reads what the job was given, calls the person tools with the job's
//! token where it tests what the writer may do, and completes the job with a
//! canned answer through `/internal/jobs/{id}/complete`.
//!
//! The world: workspace "Local" (its owner asks), project `Example` (prefix
//! `EX`) with repository `app` (acme/app on GitHub). `app`'s base line is
//! `c1..c8` with the tag `v0.1.0` at c1, and three finished tasks after it:
//! `EX-1 Search the board` (#41, c2), `EX-2 Sign in again` (c3) and
//! `EX-3 Move CI to new runners` (c4). Every text here is invented.

use async_graphql::{Request, Variables};
use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::{self, CurrentUser};
use hulahoop_server::db::{now_rfc3339, Db};
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use hulahoop_server::services::releases::{RecordedTag, ReleaseHistoryService};
use hulahoop_server::services::{MilestoneService, RunnerJobService};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-release-notes";
const LUMI_MODEL: &str = "opencode-go/model-x";

/// The notes before anything is written: one line per ticked task.
const PLAIN: &str = "- Search the board (#41)\n- Sign in again\n- Move CI to new runners";
/// The plain lines with `EX-3` left out.
const PLAIN_WITHOUT_CI: &str = "- Search the board (#41)\n- Sign in again";
const NOTHING_NEW: &str = "Nothing new in this release.";

/// A canned answer in the approved shape.
const ANSWER: &str = "Search and sign-in work better in this release.\n\n## Highlights\n\n- **You can search the board.** Type a word and the board shows the cards that hold it.\n\n## Fixed\n\n- **Signing in failed after an update.** You now stay signed in.";

/// The five tools the writer may call (the plan's D2).
const WRITER_TOOLS: [&str; 5] = [
    "list_releases",
    "preview_release",
    "read_comments",
    "read_release",
    "read_task",
];
const ONLY_READS: &str = "the notes writer only reads releases and tasks";
const NOT_IN_THE_NOTES: &str = "this task is not in the notes";
const READ_ENOUGH: &str = "you have read enough; write the notes now from what you have read";
const TOO_MANY: &str =
    "too many notes were written for this repository in the last hour; try again later";

/// The commit at `position` on the test line.
fn commit(position: i64) -> String {
    format!("{position:07x}{}", "c".repeat(33))
}

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    project: Uuid,
    repo: Uuid,
    milestone: Uuid,
    /// EX-1, EX-2, EX-3.
    tasks: [Uuid; 3],
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A claimed `lumi` job: its id, the token its spec carries and its payload.
struct Job {
    id: Uuid,
    token: String,
    payload: Value,
}

async fn seed_place(db: &Db, workspace: Uuid) -> (Uuid, Uuid) {
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = now_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Example','EX',?)")
        .bind(project).bind(workspace).bind(&now)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'app','https://github.com/acme/app.git','1',?)")
        .bind(repo).bind(project).bind(&now)
        .execute(&db.pool).await.unwrap();
    let line: Vec<String> = (1..=8).map(commit).collect();
    let tag = RecordedTag {
        name: "v0.1.0".into(),
        revision: commit(1),
        tagged_at: None,
    };
    ReleaseHistoryService::new(db)
        .record(repo, 1, &line, &[tag])
        .await
        .unwrap();
    (project, repo)
}

/// A Done task `EX-{number}` of `repo`, merged at line position `at`.
async fn seed_task(
    db: &Db,
    place: (Uuid, Uuid, Uuid),
    number: i64,
    title: &str,
    at: i64,
    pr: Option<i64>,
) -> Uuid {
    let (workspace, project, repo) = place;
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query(
        "insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, merge_revision, pr_number, created_at, updated_at)
         values (?, ?, ?, ?, ?, ?, ?, ?, 'done', ?, ?, ?, ?)",
    )
    .bind(id).bind(workspace).bind(project).bind(repo)
    .bind(format!("EX-{number}")).bind(number).bind(title)
    .bind(format!("Description of task {number}, which the writer reads with read_task."))
    .bind(commit(at)).bind(pr).bind(&now).bind(&now)
    .execute(&db.pool).await.unwrap();
    id
}

/// The world above; `writer` connects the workspace's Lumi harness.
async fn fixture(writer: bool) -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-release-notes-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let (project, repo) = seed_place(&db, workspace).await;
    let place = (workspace, project, repo);
    let tasks = [
        seed_task(&db, place, 1, "Search the board", 2, Some(41)).await,
        seed_task(&db, place, 2, "Sign in again", 3, None).await,
        seed_task(&db, place, 3, "Move CI to new runners", 4, None).await,
    ];
    let milestone = MilestoneService::new(&db)
        .create(
            workspace,
            Some(project),
            "Spring".into(),
            String::new(),
            None,
        )
        .await
        .unwrap()
        .id;
    let mut engine = Engine::new(db);
    // Nothing here may reach the real GitHub.
    engine.github_api = "http://127.0.0.1:9".into();
    let engine = Arc::new(engine);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    if writer {
        engine
            .set_workspace_lumi(workspace, "pi", LUMI_MODEL)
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
        project,
        repo,
        milestone,
        tasks,
    }
}

fn ids(tasks: &[Uuid]) -> Value {
    json!(tasks.iter().map(Uuid::to_string).collect::<Vec<_>>())
}

impl Fixture {
    /// The app's GraphQL as the owner: the data, or the first error's message.
    async fn gql(&self, query: &str, variables: Value) -> Result<Value, String> {
        let request = Request::new(query)
            .variables(Variables::from_json(variables))
            .data(CurrentUser { id: self.owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        match response.errors.first() {
            Some(error) => Err(error.message.clone()),
            None => Ok(response.data.into_json().unwrap()),
        }
    }

    /// `writeReleaseNotes` at c8 with `left_out` unticked.
    async fn write(&self, left_out: &[Uuid], again: bool) -> Result<Value, String> {
        let query = format!(
            r#"mutation($leftOut: [ID!], $again: Boolean) {{ writeReleaseNotes(repoId: "{}", commit: "{}", leftOut: $leftOut, again: $again) {{ state written reason taskCount }} }}"#,
            self.repo,
            commit(8)
        );
        let data = self
            .gql(&query, json!({ "leftOut": ids(left_out), "again": again }))
            .await?;
        Ok(data["writeReleaseNotes"].clone())
    }

    /// `Repo.releasePreview` at c8 with `left_out` unticked.
    async fn preview(&self, left_out: &[Uuid]) -> Value {
        let query = format!(
            r#"query($leftOut: [ID!]) {{ repo(id: "{}") {{ releasePreview(commit: "{}", leftOut: $leftOut) {{ notes notesWriting {{ state written reason taskCount }} }} }} }}"#,
            self.repo,
            commit(8)
        );
        let data = self
            .gql(&query, json!({ "leftOut": ids(left_out) }))
            .await
            .unwrap_or_else(|error| panic!("releasePreview was refused: {error}"));
        data["repo"]["releasePreview"].clone()
    }

    /// A draft stored as a save leaves it: target c8, `notes` as given.
    async fn draft(&self, version: &str, notes: Option<&str>, left_out: &[Uuid]) -> Uuid {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        sqlx::query(
            "insert into releases (id, workspace_id, milestone_id, repo_id, version, target, target_commit, notes, prerelease, created_by, created_at, updated_at)
             values (?, ?, ?, ?, ?, 'main', ?, ?, 0, ?, ?, ?)",
        )
        .bind(id).bind(self.workspace).bind(self.milestone).bind(self.repo)
        .bind(version).bind(commit(8)).bind(notes).bind(self.owner).bind(&now).bind(&now)
        .execute(&self.engine.db.pool).await.unwrap();
        for task in left_out {
            sqlx::query("insert into release_left_out (release_id, issue_id) values (?, ?)")
                .bind(id)
                .bind(task)
                .execute(&self.engine.db.pool)
                .await
                .unwrap();
        }
        id
    }

    /// `release(id)` with its notes.
    async fn release(&self, id: Uuid) -> Value {
        let query = format!(
            r#"{{ release(id: "{id}") {{ notes notesEdited notesWriting {{ state written reason taskCount }} }} }}"#
        );
        let data = self
            .gql(&query, json!({}))
            .await
            .unwrap_or_else(|error| panic!("release was refused: {error}"));
        data["release"].clone()
    }

    /// The notes column of a stored release.
    async fn stored_notes(&self, id: Uuid) -> Option<String> {
        sqlx::query_scalar("select notes from releases where id = ?")
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn lumi_jobs(&self) -> i64 {
        self.count("select count(*) from runner_jobs where kind = 'lumi'")
            .await
    }

    async fn writings(&self) -> i64 {
        self.count("select count(*) from release_writings").await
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

    /// The runner's claim of the next `lumi` job.
    async fn claim(&self) -> Job {
        let (status, envelope) = self
            .post("/internal/jobs/claim", SERVER_TOKEN, json!({"lumi": true}))
            .await;
        assert_eq!(status, 200, "{envelope}");
        assert!(envelope.is_object(), "no lumi job was queued: {envelope}");
        Job {
            id: Uuid::parse_str(envelope["job"]["id"].as_str().unwrap()).unwrap(),
            token: envelope["spec"]["mcp_token"].as_str().unwrap().to_string(),
            payload: envelope["spec"]["payload"].clone(),
        }
    }

    /// The runner reports the job finished with `body` (`result` or `error`).
    async fn finish(&self, job: Uuid, body: Value) {
        let path = format!("/internal/jobs/{job}/complete");
        let (status, answer) = self.post(&path, SERVER_TOKEN, body).await;
        assert_eq!(status, 200, "{answer}");
    }

    async fn answer(&self, job: Uuid, reply: &str) {
        self.finish(job, json!({"result": {"reply": reply}})).await;
    }

    /// Ask for the notes of `left_out`'s complement, claim the job and answer
    /// it with `reply`.
    async fn written(&self, left_out: &[Uuid], reply: &str) {
        let asked = self.write(left_out, false).await.unwrap();
        assert_eq!(asked["state"], "WRITING", "{asked}");
        let job = self.claim().await;
        self.answer(job.id, reply).await;
    }

    async fn rpc(&self, bearer: &str, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let (status, body) = self.post("/mcp", bearer, body).await;
        assert_eq!(status, 200, "{method}: {body}");
        body
    }

    /// `tools/call`'s result: `(isError, text)`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> (bool, String) {
        let params = json!({"name": tool, "arguments": arguments});
        let body = self.rpc(bearer, "tools/call", params).await;
        if body["error"].is_object() {
            return (true, body["error"]["message"].to_string());
        }
        let result = &body["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        (result["isError"] == true, text.to_string())
    }

    async fn listed(&self, bearer: &str) -> BTreeSet<String> {
        let body = self.rpc(bearer, "tools/list", json!({})).await;
        body["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools: {body}"))
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect()
    }

    /// A `lumi` job queued as a conversation or a routine would queue it.
    async fn queue_lumi(&self, extra: Value) {
        let mut payload = json!({
            "workspace_id": self.workspace,
            "asked_by": self.owner,
            "adapter": "pi",
            "model": LUMI_MODEL,
            "system_prompt": "You are Lumi.",
            "message": "What happened lately?",
            "history": [],
        });
        for (key, value) in extra.as_object().unwrap() {
            payload[key] = value.clone();
        }
        RunnerJobService::new(&self.engine.db)
            .queue(self.repo, None, "lumi", payload)
            .await
            .unwrap();
    }
}

fn shipped_skill() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/release-notes.md");
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} cannot be read: {error}", path.display()))
}

mod failures;
mod shape;
mod skill;
mod tools;
