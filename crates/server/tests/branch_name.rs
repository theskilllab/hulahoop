//! The branch a task's pull request is opened from: its key and title by
//! default, or the name an agent gave through `name_branch` when a skill or
//! the repository sets a convention.

use chrono::Utc;
use hulahoop_server::api::ApiState;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::model::Issue;
use hulahoop_server::services::{IssueService, RunnerJobService};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-tests";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    dir: PathBuf,
    repo: Uuid,
    /// `SHP-1`, "Cart: keep the total in step".
    task: Uuid,
    /// `SHP-2`.
    other: Uuid,
    /// A finished run of `task`.
    run: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-branch-name-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let now = Utc::now();
    let (project, repo, agent, run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Shop','SHP',?)")
        .bind(project).bind(workspace).bind(now)
        .execute(&db.pool).await.unwrap();
    // A gitflow repository: pull requests are opened against `develop`.
    sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, created_at) values (?,?,'shop','/srv/shop','develop','1',?)")
        .bind(repo).bind(project).bind(now)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','opencode-go/model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now)
        .execute(&db.pool).await.unwrap();
    let mut tasks = Vec::new();
    for (number, title) in [(1, "Cart: keep the total in step"), (2, "Another task")] {
        let id = Uuid::now_v7();
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,?,?,?,?,'The body.','in_review',?,?)")
            .bind(id).bind(workspace).bind(project).bind(repo)
            .bind(format!("SHP-{number}")).bind(number).bind(title).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
        tasks.push(id);
    }
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, summary, head_revision, created_at, finished_at) values (?,?,?,?,3,'develop','prompt',?,'succeeded','model-x','Built it.','abc123',?,?)")
        .bind(run).bind(tasks[0]).bind(repo).bind(agent)
        .bind(dir.join("runs/dev").to_string_lossy().to_string()).bind(now).bind(now)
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
        dir,
        repo,
        task: tasks[0],
        other: tasks[1],
        run,
    }
}

impl Fixture {
    async fn issue(&self, id: Uuid) -> Issue {
        IssueService::new(&self.engine.db).get(id).await.unwrap()
    }

    async fn refused(&self, name: &str) -> String {
        let task = self.issue(self.task).await;
        let error = self.engine.name_branch(&task, name).await.unwrap_err();
        format!("{error:#}")
    }

    /// The branch the runner is told to push to when it opens the task's
    /// pull request.
    async fn pushed_branch(&self) -> String {
        RunnerJobService::new(&self.engine.db)
            .queue(
                self.repo,
                Some(self.task),
                "open_pr",
                json!({ "run_id": self.run }),
            )
            .await
            .unwrap();
        let envelope: Value = reqwest::Client::new()
            .post(format!("{}/internal/jobs/claim", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        envelope["spec"]["pull_request"]["branch"]
            .as_str()
            .unwrap_or_else(|| panic!("no branch in {envelope}"))
            .to_string()
    }
}

#[tokio::test]
async fn a_pull_request_branch_is_the_tasks_key_and_title() {
    let f = fixture().await;
    assert_eq!(f.pushed_branch().await, "shp-1-cart-keep-the-total-in-step");
}

#[tokio::test]
async fn a_named_branch_is_the_one_pushed() {
    let f = fixture().await;
    let task = f.issue(f.task).await;
    let stored = f
        .engine
        .name_branch(&task, " feat/SHP-1-cart-total ")
        .await
        .unwrap();
    assert_eq!(stored, "feat/SHP-1-cart-total");
    assert_eq!(f.pushed_branch().await, "feat/SHP-1-cart-total");
}

#[tokio::test]
async fn a_later_name_replaces_an_earlier_one_until_the_pull_request_opens() {
    let f = fixture().await;
    let task = f.issue(f.task).await;
    f.engine.name_branch(&task, "feat/first").await.unwrap();
    f.engine.name_branch(&task, "fix/second").await.unwrap();
    assert_eq!(f.pushed_branch().await, "fix/second");

    IssueService::new(&f.engine.db)
        .set_pull_request(f.task, 7, None, Some("fix/second"))
        .await
        .unwrap();
    let refusal = f.refused("feat/third").await;
    assert!(
        refusal.contains("already open on `fix/second`"),
        "{refusal}"
    );
    assert_eq!(f.pushed_branch().await, "fix/second");
}

#[tokio::test]
async fn a_name_that_is_not_the_tasks_to_take_is_refused() {
    let f = fixture().await;
    let refusal = f.refused("develop").await;
    assert!(refusal.contains("opened against"), "{refusal}");
    let refusal = f.refused("feat/has space").await;
    assert!(refusal.contains("letters, digits"), "{refusal}");

    // Another task's branch, whether its pull request is open or only named.
    let other = f.issue(f.other).await;
    f.engine.name_branch(&other, "feat/taken").await.unwrap();
    let refusal = f.refused("feat/taken").await;
    assert!(refusal.contains("the branch of SHP-2"), "{refusal}");
    IssueService::new(&f.engine.db)
        .set_pull_request(f.other, 9, None, Some("feat/open"))
        .await
        .unwrap();
    let refusal = f.refused("feat/open").await;
    assert!(refusal.contains("the branch of SHP-2"), "{refusal}");
    // The name SHP-2 gave up when its pull request opened elsewhere is free.
    let task = f.issue(f.task).await;
    f.engine.name_branch(&task, "feat/taken").await.unwrap();

    // Nothing refused left a name behind on the way.
    assert_eq!(f.pushed_branch().await, "feat/taken");
}

#[tokio::test]
async fn a_task_with_no_repository_has_no_branch_to_name() {
    let f = fixture().await;
    sqlx::query("update issues set repo_id = null where id = ?")
        .bind(f.task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let refusal = f.refused("feat/x").await;
    assert!(refusal.contains("no repository"), "{refusal}");
}
