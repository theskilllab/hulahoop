//! `/internal/update`: what an update would cut off, and the hold it takes on
//! the queue while it swaps the binary.

use super::{router, ApiState};
use crate::db::Db;
use crate::engine::Engine;
use crate::services::{RunService, RunnerJobService};
use chrono::{Duration, Utc};
use reqwest::Method;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const KEY: &str = include_str!("../../../tests/fixtures/github_app_key.pem");
const UPDATE_WAIT: &str = "Waiting for an update of Hulahoop to finish";

/// A served router over a database with one repository, one agent and two
/// tasks that have no runs yet.
struct Served {
    base: String,
    engine: Arc<Engine>,
    directory: PathBuf,
    repo: Uuid,
    agent: Uuid,
    /// `UPD-1`, "Hold the queue".
    first: Uuid,
    /// `UPD-2`, "Wait for it".
    second: Uuid,
}

async fn served() -> Served {
    let directory = env::temp_dir().join(format!("hulahoop-update-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (first, second) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Up',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'web','/srv/web','1',?)")
        .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Developer','pi','opencode-go/model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    for (id, key, number, title) in [
        (first, "UPD-1", 1, "Hold the queue"),
        (second, "UPD-2", 2, "Wait for it"),
    ] {
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,?,?,?,'in_progress',?,?)")
            .bind(id).bind(workspace).bind(key).bind(number).bind(title).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    }
    let mut engine = Engine::new(db);
    // Nothing answers here, so no request leaves the machine.
    engine.github_api = "http://127.0.0.1:9".into();
    engine.pi_bin = directory.join("no-pi");
    engine.release = Some("0.4.0".into());
    engine.set_github_app("5834164", KEY).await.unwrap();
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let engine = Arc::new(engine);
    let state = Arc::new(ApiState {
        engine: engine.clone(),
        token: "runner-token".into(),
        runner_id_default: "runner".into(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router(state)).await;
    });
    Served {
        base,
        engine,
        directory,
        repo,
        agent,
        first,
        second,
    }
}

impl Served {
    /// A repo-less run on `issue` with the given status.
    async fn run(&self, issue: Uuid, status: &str) -> Uuid {
        let id = Uuid::now_v7();
        let artifacts = self.directory.join(id.to_string());
        fs::create_dir_all(&artifacts).unwrap();
        let now = Utc::now() - Duration::seconds(2);
        let started = (status == "running").then_some(now);
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at, claimed_at) values (?,?,null,?,1,'','prompt',?,?,'opencode-go/model-x',?,?,?)")
            .bind(id).bind(issue).bind(self.agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(status).bind(now).bind(started).bind(started)
            .execute(&self.engine.db.pool).await.unwrap();
        id
    }

    /// A queued fetch of the repository for `issue`.
    async fn fetch(&self, issue: Option<Uuid>) -> Uuid {
        RunnerJobService::new(&self.engine.db)
            .queue(self.repo, issue, "fetch", json!({}))
            .await
            .unwrap()
    }

    async fn call(&self, method: Method, path: &str, token: bool, body: Value) -> (u16, Value) {
        let mut request = reqwest::Client::new()
            .request(method, format!("{}{path}", self.base))
            .json(&body);
        if token {
            request = request.header("authorization", "Bearer runner-token");
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let value = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, value)
    }

    async fn status(&self) -> Value {
        let (status, body) = self
            .call(Method::GET, "/internal/update", true, json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn hold(&self) -> Value {
        let (status, body) = self
            .call(Method::POST, "/internal/update/hold", true, json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn release(&self) {
        let (status, body) = self
            .call(Method::DELETE, "/internal/update/hold", true, json!({}))
            .await;
        assert_eq!(status, 204, "{body}");
    }

    async fn claim_run(&self) -> Value {
        let (status, body) = self
            .call(Method::POST, "/internal/runs/claim", true, json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn claim_job(&self) -> Value {
        let (status, body) = self
            .call(Method::POST, "/internal/jobs/claim", true, json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn wait_reason(&self, run: Uuid) -> Option<String> {
        RunService::new(&self.engine.db)
            .get(run)
            .await
            .unwrap()
            .wait_reason
    }
}

#[tokio::test]
async fn the_status_names_the_version_and_every_active_run_and_job() {
    let served = served().await;
    served.run(served.first, "running").await;
    let fetch = served.fetch(Some(served.first)).await;
    RunnerJobService::new(&served.engine.db)
        .claim(false)
        .await
        .unwrap()
        .expect("the fetch is claimed");
    // A job cut off by a crash long ago does not keep an update out.
    sqlx::query("insert into runner_jobs (id, repo_id, issue_id, kind, payload, status, created_at, claimed_at) values (?,?,null,'open_pr','{}','running',?,?)")
        .bind(Uuid::now_v7()).bind(served.repo)
        .bind((Utc::now() - Duration::minutes(41)).to_rfc3339())
        .bind((Utc::now() - Duration::minutes(40)).to_rfc3339())
        .execute(&served.engine.db.pool).await.unwrap();

    let body = served.status().await;

    assert_eq!(
        body,
        json!({
            "version": "0.4.0",
            "held": false,
            "active": [
                {"kind": "run", "task": "UPD-1", "title": "Hold the queue", "agent": "Developer"},
                {"kind": "job", "job": "fetch", "task": "UPD-1"},
            ],
        }),
        "job {fetch}"
    );
    let _ = fs::remove_dir_all(&served.directory);
}

#[tokio::test]
async fn a_job_with_no_task_is_named_with_a_null_task() {
    let served = served().await;
    served.fetch(None).await;
    RunnerJobService::new(&served.engine.db)
        .claim(false)
        .await
        .unwrap()
        .expect("the fetch is claimed");

    let body = served.status().await;

    assert_eq!(
        body["active"],
        json!([{"kind": "job", "job": "fetch", "task": null}])
    );
    let _ = fs::remove_dir_all(&served.directory);
}

#[tokio::test]
async fn a_server_with_no_release_says_null() {
    let directory = env::temp_dir().join(format!("hulahoop-update-dev-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    let mut engine = Engine::new(db);
    engine.release = None;
    let state = Arc::new(ApiState {
        engine: Arc::new(engine),
        token: "runner-token".into(),
        runner_id_default: "runner".into(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router(state)).await;
    });
    let body: Value = reqwest::Client::new()
        .get(format!("{base}/internal/update"))
        .header("authorization", "Bearer runner-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body, json!({"version": null, "held": false, "active": []}));
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_hold_with_a_running_run_is_refused_and_the_queue_still_moves() {
    let served = served().await;
    served.run(served.first, "running").await;
    let fetch = served.fetch(None).await;

    let body = served.hold().await;

    assert_eq!(body["held"], false, "{body}");
    assert_eq!(
        body["active"],
        json!([{"kind": "run", "task": "UPD-1", "title": "Hold the queue", "agent": "Developer"}])
    );
    assert!(
        served.engine.claiming().await.is_some(),
        "a refused hold leaves no hold behind"
    );
    assert!(!served.status().await["held"].as_bool().unwrap());
    let claimed = served.claim_job().await;
    assert_eq!(claimed["job"]["id"], json!(fetch), "{claimed}");
    let _ = fs::remove_dir_all(&served.directory);
}

#[tokio::test]
async fn a_hold_with_nothing_active_stops_every_claim_until_released() {
    let served = served().await;
    let queued = served.run(served.second, "queued").await;
    let fetch = served.fetch(None).await;

    let body = served.hold().await;

    assert_eq!(
        body,
        json!({"version": "0.4.0", "held": true, "active": []})
    );
    assert_eq!(served.status().await["held"], true);
    assert_eq!(served.claim_run().await, Value::Null);
    assert_eq!(served.claim_job().await, Value::Null);
    assert_eq!(
        served.wait_reason(queued).await.as_deref(),
        Some(UPDATE_WAIT)
    );
    let still: Vec<String> = sqlx::query_scalar("select status from runner_jobs where id = ?")
        .bind(fetch)
        .fetch_all(&served.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(still, ["queued"]);

    served.release().await;

    assert_eq!(served.wait_reason(queued).await, None, "the reason is gone");
    assert_eq!(served.status().await["held"], false);
    let run = served.claim_run().await;
    assert_eq!(run["run"]["id"], json!(queued), "{run}");
    let job = served.claim_job().await;
    assert_eq!(job["job"]["id"], json!(fetch), "{job}");
    let _ = fs::remove_dir_all(&served.directory);
}

#[tokio::test]
async fn an_expired_hold_counts_as_no_hold() {
    let served = served().await;
    let queued = served.run(served.second, "queued").await;
    let fetch = served.fetch(None).await;
    assert_eq!(served.hold().await["held"], true);
    assert_eq!(served.claim_run().await, Value::Null);

    *served.engine.update_hold.write().await = Some(Utc::now() - Duration::seconds(1));

    assert_eq!(served.status().await["held"], false);
    let run = served.claim_run().await;
    assert_eq!(run["run"]["id"], json!(queued), "{run}");
    let job = served.claim_job().await;
    assert_eq!(job["job"]["id"], json!(fetch), "{job}");
    let _ = fs::remove_dir_all(&served.directory);
}

/// A hold lasts ten minutes; one taken now has not expired.
#[tokio::test]
async fn a_hold_ends_about_ten_minutes_after_it_is_taken() {
    let served = served().await;
    let before = Utc::now();
    assert_eq!(served.hold().await["held"], true);
    let until = served
        .engine
        .update_hold
        .read()
        .await
        .expect("the hold is set");
    assert!(until >= before + Duration::seconds(599), "{until}");
    assert!(until <= Utc::now() + Duration::seconds(601), "{until}");
    let _ = fs::remove_dir_all(&served.directory);
}

#[tokio::test]
async fn every_update_route_wants_the_runner_token() {
    let served = served().await;
    for (method, path) in [
        (Method::GET, "/internal/update"),
        (Method::POST, "/internal/update/hold"),
        (Method::DELETE, "/internal/update/hold"),
    ] {
        let (status, body) = served.call(method.clone(), path, false, json!({})).await;
        assert_eq!(status, 401, "{method} {path}: {body}");
        assert_eq!(body, json!({"error": "bad token"}), "{method} {path}");
    }
    assert!(
        served.engine.claiming().await.is_some(),
        "a refused hold takes no hold"
    );
    let _ = fs::remove_dir_all(&served.directory);
}
