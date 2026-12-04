//! Acceptance tests for "Pi has no login of its own": a Pi run signs in only
//! through a per-provider connector, and a Pi launch with no connector for its
//! model is refused at claim, before any harness starts, with a message that
//! names the connector to add.
//!
//! The contract these tests fix (see the task's plan, "The refusal" and
//! "Claim"):
//! - A claimed Pi run whose model has a connected provider entry carries the
//!   generated `.pi/agent/auth.json` holding that provider's entry alone.
//! - A claimed Pi run with none is marked `failed` with the message, the runner
//!   gets `null`, the task stays where it was, and nothing is handed out later.
//! - A Lumi question on Pi with no key completes with the same message.

use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::model::Run;
use hulahoop_server::services::RunnerJobService;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-tests";
const MODEL: &str = "opencode-go/glm-5";
const REFUSAL: &str = "Pi cannot run opencode-go/glm-5: no OpenCode Go key is connected. \
                       Connect one in Connectors, then start the run again.";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    repo: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-pi-key-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let then = Utc::now() - Duration::minutes(10);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Keys',?)")
        .bind(project)
        .bind(workspace)
        .bind(then)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(then).execute(&db.pool).await.unwrap();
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
        repo,
    }
}

impl Fixture {
    /// A queued run of a Pi agent on [`MODEL`], on a repo-less task in To do.
    async fn queued_pi_run(&self) -> (Uuid, Uuid) {
        let pool = &self.engine.db.pool;
        let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let now = Utc::now() - Duration::seconds(3);
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'KEY-1',1,'Task','todo',?,?)")
            .bind(issue).bind(self.workspace).bind(now).bind(now)
            .execute(pool).await.unwrap();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Builder','pi',?,?,?)")
            .bind(agent).bind(self.workspace).bind(MODEL).bind(now).bind(now)
            .execute(pool).await.unwrap();
        let artifacts = self.dir.join(run.to_string());
        fs::create_dir_all(&artifacts).unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt',?,'queued',?,?)")
            .bind(run).bind(issue).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(MODEL).bind(now)
            .execute(pool).await.unwrap();
        (run, issue)
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        assert_eq!(status, 200, "{path}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    async fn run(&self, id: Uuid) -> Run {
        sqlx::query_as("select * from runs where id = ?")
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn issue_status(&self, id: Uuid) -> String {
        sqlx::query_scalar("select status from issues where id = ?")
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }
}

/// A Pi agent with an OpenCode Go key gets the generated `auth.json` holding
/// that key and nothing else, and the run records where its login came from.
#[tokio::test]
async fn a_pi_run_with_an_opencode_go_key_gets_the_generated_auth_file() {
    let f = fixture().await;
    f.engine
        .set_agent_key("opencode-go", "ocg-key")
        .await
        .unwrap();
    let (run, _) = f.queued_pi_run().await;

    let envelope = f.post("/internal/runs/claim", json!({})).await;
    assert_eq!(envelope["run"]["id"], json!(run.to_string()), "{envelope}");
    let files = envelope["spec"]["credential"]["files"]
        .as_array()
        .expect("the spec carries the credential's files")
        .clone();
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0][0], ".pi/agent/auth.json");
    let auth: Value = serde_json::from_str(files[0][1].as_str().unwrap()).unwrap();
    assert_eq!(
        auth,
        json!({"opencode-go": {"type": "api_key", "key": "ocg-key"}})
    );
    let claimed = f.run(run).await;
    assert_eq!(claimed.status, "running");
    assert_eq!(
        claimed.credential_source.as_deref(),
        Some("OpenCode Go key")
    );
    assert_eq!(claimed.connector_id.as_deref(), Some("opencode-go"));
}

/// With no key for its model the run fails at claim, before the runner gets
/// anything: the run says which connector to add, the task goes to a person
/// with that reason, and a second poll hands out nothing.
#[tokio::test]
async fn a_pi_run_without_its_providers_key_fails_before_it_starts() {
    let f = fixture().await;
    // A key for another provider does not serve the model.
    f.engine
        .set_agent_key("claude-api", "sk-ant-api-key")
        .await
        .unwrap();
    let (run, issue) = f.queued_pi_run().await;

    let envelope = f.post("/internal/runs/claim", json!({})).await;
    assert!(envelope.is_null(), "the runner was handed {envelope}");
    let failed = f.run(run).await;
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.error.as_deref(), Some(REFUSAL));
    assert!(failed.finished_at.is_some());
    assert_eq!(f.issue_status(issue).await, "blocked");

    let again = f.post("/internal/runs/claim", json!({})).await;
    assert!(again.is_null(), "a refused run was handed out: {again}");
    assert_eq!(f.run(run).await.status, "failed");
}

/// A Lumi question on Pi with no key is answered with the same message,
/// not run on the host's login and not with the generic setup failure.
#[tokio::test]
async fn a_lumi_question_on_pi_without_a_key_completes_with_the_message() {
    let f = fixture().await;
    let job = RunnerJobService::new(&f.engine.db)
        .queue(
            f.repo,
            None,
            "lumi",
            json!({"workspace_id": f.workspace.to_string(), "adapter": "pi", "model": MODEL, "message": "hi"}),
        )
        .await
        .unwrap();

    let envelope = f.post("/internal/jobs/claim", json!({"lumi": true})).await;
    assert!(envelope.is_null(), "the runner was handed {envelope}");
    let (status, error): (String, Option<String>) =
        sqlx::query_as("select status, error from runner_jobs where id = ?")
            .bind(job)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(status, "failed");
    assert_eq!(error.as_deref(), Some(REFUSAL));
}
