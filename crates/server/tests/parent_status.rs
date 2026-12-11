//! Acceptance tests for "A parent's status follows its sub-tasks, and moving
//! the parent moves them" (see the task's plan, D1 to D8).
//!
//! The contract these tests fix:
//! - A parent's stored status is derived from its sub-tasks that are not
//!   cancelled, after every change that can alter it: Done when every one is
//!   finished, Blocked when every unfinished one is blocked, In review when every
//!   unfinished one is in review, In progress when any has started or finished,
//!   To do when any is in To do, Backlog otherwise. A sub-task has started when
//!   a runner claimed one of its runs.
//! - A derived Blocked carries no `status_before_blocked`.
//! - A person's move of a parent to To do queues its Backlog sub-tasks; to
//!   Backlog returns its unstarted To do sub-tasks; to any other status is
//!   refused, through the app and through the MCP tool alike.
//! - A Done parent leaves Done when a sub-task is reopened or added, and a
//!   person cannot reopen it directly.

use chrono::{Duration, Utc};
use hulahoop_core::{IssueEvent, IssueStatus};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::changes::Change;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::model::Issue;
use hulahoop_server::services::IssueService;
use hulahoop_server::tasks::NewIssue;
use hulahoop_server::{auth, changes, gql};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::time;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-tests";

/// The Architect plans in To do, the Developer builds in In progress, and a
/// person reads the work in In review.
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: @Architect\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: To do\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\nNext: To do\n\n## Done\n\nUsers: human\n\nNext: none\n";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    /// Project "Shop": `api`, `web` and `docs`.
    shop: Uuid,
    api: Uuid,
    web: Uuid,
    docs: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-parent-status-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let then = Utc::now() - Duration::minutes(10);
    let shop = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Shop','SHP',?)",
    )
    .bind(shop)
    .bind(workspace)
    .bind(then)
    .execute(&db.pool)
    .await
    .unwrap();
    let (api, web, docs) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    for (minute, id, name, description) in [
        (0, api, "api", "The billing API."),
        (1, web, "web", "The storefront."),
        (2, docs, "docs", "The documentation."),
    ] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, description, created_at, onboarded_at) values (?,?,?,?,'main','1',?,?, '2026-01-01T00:00:00Z')")
            .bind(id).bind(shop).bind(name).bind(format!("/srv/{name}"))
            .bind(description).bind(then + Duration::minutes(minute))
            .execute(&db.pool).await.unwrap();
    }
    for name in ["Architect", "Developer"] {
        let id = Uuid::now_v7();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        for repo in [api, web, docs] {
            sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'',?)")
                .bind(id).bind(repo).bind(then)
                .execute(&db.pool).await.unwrap();
        }
    }
    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();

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
        api,
        web,
        docs,
    }
}

impl Fixture {
    /// A Backlog task of Shop in `repo` (none for `None`).
    async fn file(&self, title: &str, repo: Option<Uuid>) -> Uuid {
        let task = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                title: title.into(),
                body: format!("The part about {title}."),
                ..NewIssue::default()
            })
            .await
            .unwrap()
            .id;
        sqlx::query("update issues set repo_id = ? where id = ?")
            .bind(repo)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        task
    }

    /// A parent with one sub-task per repository given, in that order.
    async fn parent_of(&self, title: &str, repos: &[Uuid]) -> (Uuid, Vec<Uuid>) {
        let parent = self.file(title, None).await;
        let mut subs = Vec::new();
        for (i, repo) in repos.iter().enumerate() {
            let sub = self
                .file(&format!("{title} part {}", i + 1), Some(*repo))
                .await;
            self.engine.link_sub_task(sub, parent).await.unwrap();
            subs.push(sub);
        }
        (parent, subs)
    }

    async fn issue(&self, task: Uuid) -> Issue {
        IssueService::new(&self.engine.db).get(task).await.unwrap()
    }

    async fn key(&self, task: Uuid) -> String {
        self.issue(task).await.issue_key
    }

    async fn status(&self, task: Uuid) -> String {
        self.issue(task).await.status
    }

    async fn live_run(&self, task: Uuid) -> Option<Uuid> {
        sqlx::query_scalar(
            "select id from runs where issue_id = ? and status in ('queued', 'running') order by created_at desc limit 1",
        )
        .bind(task)
        .fetch_optional(&self.engine.db.pool)
        .await
        .unwrap()
    }

    async fn run_count(&self, task: Uuid) -> i64 {
        sqlx::query_scalar("select count(*) from runs where issue_id = ?")
            .bind(task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn server_comments(&self, task: Uuid) -> Vec<String> {
        sqlx::query_scalar(
            "select body from comments where issue_id = ? and author_type = 'server' order by created_at",
        )
        .bind(task)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    async fn to_do(&self, task: Uuid) {
        self.engine.move_to(task, IssueStatus::Todo).await.unwrap();
    }

    /// Ends the task's live run, as a runner that finished it would, so the
    /// task can merge.
    async fn end_live_run(&self, task: Uuid) {
        sqlx::query("update runs set status = 'succeeded' where issue_id = ? and status in ('queued', 'running')")
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// Merges a task: its run is over, it sits in In review, and the merge
    /// event every merge path ends in moves it to Done.
    async fn merge(&self, task: Uuid) {
        self.end_live_run(task).await;
        sqlx::query("update issues set status = 'in_review', merged_at = ? where id = ?")
            .bind(Utc::now())
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        self.engine
            .transition(task, IssueEvent::Merge)
            .await
            .unwrap();
    }

    async fn gql(&self, query: String) -> Result<Value, String> {
        let owner = self.engine.db.local_user_id().await.unwrap();
        let request = async_graphql::Request::new(query).data(CurrentUser { id: owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        if let Some(e) = response.errors.first() {
            return Err(e.message.clone());
        }
        Ok(response.data.into_json().unwrap())
    }

    async fn spec(&self, run: Uuid) -> Value {
        let res = self
            .http
            .get(format!("{}/internal/runs/{run}/spec", self.base))
            .bearer_auth(SERVER_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        res.json().await.unwrap()
    }

    async fn run_token(&self, run: Uuid) -> String {
        let spec = self.spec(run).await;
        spec["mcp_token"]
            .as_str()
            .unwrap_or_else(|| panic!("the spec carries no mcp_token: {spec}"))
            .to_string()
    }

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
        Ok(serde_json::from_str(text).unwrap_or_else(|_| panic!("{tool}: not JSON: {text}")))
    }

    async fn complete(&self, run: Uuid, completion: Value) {
        let status = self
            .http
            .post(format!("{}/internal/runs/{run}/complete", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&completion)
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 200);
    }

    /// The Architect's turn ends with `done` and a plan: the task moves on.
    async fn hand_on(&self, run: Uuid) {
        let token = self.run_token(run).await;
        self.call(&token, "record_verdict", json!({"verdict": "done"}))
            .await
            .unwrap();
        self.complete(
            run,
            json!({"status": "succeeded", "body": "Planned it.", "plan": "# Plan\n\nDo it.\n"}),
        )
        .await;
    }

    /// A finished run left a head on `task`, so a move to Done has something
    /// to land when the project has no pull requests.
    async fn published(&self, task: Uuid) {
        let now = Utc::now();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, summary, head_revision, created_at, finished_at) select ?, id, repo_id, (select id from agents limit 1), 1, 'main', 'prompt', 'runs/dev', 'succeeded', 'model-x', 'Built it.', 'abc123', ?, ? from issues where id = ?")
            .bind(Uuid::now_v7())
            .bind(now)
            .bind(now)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// Puts a task in a status by SQL alone, so nothing follows: the setup
    /// for a case whose last step is the move under test.
    async fn put(&self, task: Uuid, status: &str) {
        let merged = (status == "done").then(Utc::now);
        sqlx::query("update issues set status = ?, merged_at = ? where id = ?")
            .bind(status)
            .bind(merged)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// A runner claims the oldest queued run, as `/internal/runs/claim` does.
    async fn claim(&self) -> Uuid {
        let (run, _) = self
            .engine
            .claim_run("runner-test", None)
            .await
            .unwrap()
            .expect("a queued run to claim");
        run.id
    }

    async fn status_of_run(&self, run: Uuid) -> String {
        sqlx::query_scalar("select status from runs where id = ?")
            .bind(run)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// `moveIssue` as the app calls it: the board, the list, the panel and the
    /// Inbox all go through it.
    async fn move_issue(&self, task: Uuid, status: &str) -> Result<Value, String> {
        self.gql(format!(
            r#"mutation {{ moveIssue(issueId: "{task}", status: "{status}") {{ id status }} }}"#
        ))
        .await
    }

    async fn moves(&self, task: Uuid) -> Vec<String> {
        let data = self
            .gql(format!(r#"{{ issue(id: "{task}") {{ moves }} }}"#))
            .await
            .unwrap();
        serde_json::from_value(data["issue"]["moves"].clone()).unwrap()
    }

    async fn person_token(&self) -> String {
        let owner = self.engine.db.local_user_id().await.unwrap();
        auth::create_api_token(&self.engine.db, owner, "mcp")
            .await
            .unwrap()
            .1
    }

    /// The person MCP tool `move_task`.
    async fn move_task(&self, task: Uuid, status: &str) -> Result<Value, String> {
        let person = self.person_token().await;
        let key = self.key(task).await;
        self.call(&person, "move_task", json!({"task": key, "status": status}))
            .await
    }
}

/// Every change the hub publishes until it has been quiet for a while.
async fn settle(events: &mut broadcast::Receiver<Arc<Change>>) -> Vec<Change> {
    let mut seen = Vec::new();
    let mut wait = changes::COALESCE * 10;
    while let Ok(Ok(change)) = time::timeout(wait, events.recv()).await {
        seen.push((*change).clone());
        wait = changes::COALESCE * 4;
    }
    seen
}

// --- Done when 1: a sub-task moves, the parent follows ---------------------------------

/// Done when 1: the first sub-task to To do takes a Backlog parent to To do;
/// once a runner claims its run, the parent is In progress.
#[tokio::test]
async fn the_first_sub_task_to_to_do_takes_the_parent_along_and_its_claimed_run_makes_it_in_progress(
) {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    assert_eq!(f.status(parent).await, "backlog", "all in Backlog");

    f.to_do(subs[0]).await;
    assert_eq!(f.status(parent).await, "todo", "a sub-task is queued");
    assert!(f.live_run(subs[0]).await.is_some());

    f.claim().await;
    assert_eq!(
        f.status(parent).await,
        "in_progress",
        "a runner claimed a sub-task's run"
    );
}

// --- Done when 2: the table ------------------------------------------------------------

/// Three done and the last one in review: every unfinished one is in review.
#[tokio::test]
async fn three_done_and_the_last_in_review_make_the_parent_in_review() {
    let f = fixture().await;
    let (parent, subs) = f
        .parent_of("Checkout", &[f.api, f.web, f.docs, f.api])
        .await;
    for sub in &subs[..3] {
        f.put(*sub, "done").await;
    }
    f.engine
        .move_to(subs[3], IssueStatus::InReview)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "in_review");
}

/// One in review while another is in progress: In progress, not In review.
#[tokio::test]
async fn one_in_review_and_one_in_progress_make_the_parent_in_progress() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.put(subs[0], "in_progress").await;
    f.engine
        .move_to(subs[1], IssueStatus::InReview)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "in_progress");
}

/// Every unfinished sub-task blocked: the parent is Blocked, and the block is
/// derived, so it remembers no status of its own to go back to.
#[tokio::test]
async fn every_unfinished_sub_task_blocked_makes_the_parent_blocked_with_nothing_to_restore() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web, f.docs]).await;
    f.put(subs[0], "done").await;
    f.put(subs[1], "blocked").await;
    f.engine
        .move_to(subs[2], IssueStatus::Blocked)
        .await
        .unwrap();
    let parent = f.issue(parent).await;
    assert_eq!(parent.status, "blocked");
    assert_eq!(parent.status_before_blocked, None, "a derived block");
    assert!(parent.merged_at.is_none());
}

/// One blocked and one running: In progress (the app draws the marker).
#[tokio::test]
async fn one_blocked_and_one_running_make_the_parent_in_progress() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.to_do(subs[0]).await;
    f.claim().await;
    f.engine
        .move_to(subs[1], IssueStatus::Blocked)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "in_progress");
}

/// D1: some done and the rest still in Backlog is In progress: the work has
/// begun and is not finished.
#[tokio::test]
async fn some_done_and_the_rest_in_backlog_make_the_parent_in_progress() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.merge(subs[0]).await;
    let parent = f.issue(parent).await;
    assert_eq!(parent.status, "in_progress");
    assert!(parent.merged_at.is_none());
}

/// A To do sub-task whose run is only queued has not started: To do.
#[tokio::test]
async fn a_queued_sub_task_that_no_runner_claimed_leaves_the_parent_in_to_do() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.to_do(subs[1]).await;
    assert!(f.live_run(subs[1]).await.is_some(), "queued");
    assert_eq!(f.status(parent).await, "todo");
}

// --- Done when 3: moving the parent to To do -------------------------------------------

/// Done when 3: moving a parent to To do queues every sub-task in Backlog;
/// they start in order, one at a time.
#[tokio::test]
async fn moving_a_parent_to_to_do_queues_its_sub_tasks_and_they_start_in_order() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.api, f.api]).await;

    let moved = f
        .move_issue(parent, "todo")
        .await
        .unwrap_or_else(|e| panic!("a parent moves to To do: {e}"));
    assert_eq!(moved["moveIssue"]["status"], "todo", "{moved}");
    for sub in &subs {
        assert_eq!(f.status(*sub).await, "todo", "every sub-task is queued");
    }
    assert!(f.live_run(subs[0]).await.is_some(), "the first starts");
    assert_eq!(f.run_count(subs[1]).await, 0, "one at a time");
    assert_eq!(f.run_count(subs[2]).await, 0, "one at a time");
    assert_eq!(f.run_count(parent).await, 0, "a parent never runs");

    f.merge(subs[0]).await;
    assert!(
        f.live_run(subs[1]).await.is_some(),
        "the second follows the first: {:?}",
        f.server_comments(subs[1]).await
    );
    assert_eq!(f.run_count(subs[2]).await, 0, "the third still waits");
}

/// D5: a parent already in To do can be moved to To do again, to queue the
/// sub-tasks still in Backlog.
#[tokio::test]
async fn moving_a_parent_already_in_to_do_queues_the_rest_of_its_sub_tasks() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web, f.docs]).await;
    f.to_do(subs[0]).await;
    assert_eq!(f.status(parent).await, "todo");

    f.move_issue(parent, "todo")
        .await
        .unwrap_or_else(|e| panic!("the rest are queued: {e}"));
    for sub in &subs {
        assert_eq!(f.status(*sub).await, "todo");
    }
}

/// The panel's "Move to To do" (`planIssue`) on a parent queues its sub-tasks
/// too, and starts no run on the parent.
#[tokio::test]
async fn planning_a_parent_queues_its_sub_tasks() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.gql(format!(
        r#"mutation {{ planIssue(issueId: "{parent}", planned: true) {{ id status }} }}"#
    ))
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    for sub in &subs {
        assert_eq!(f.status(*sub).await, "todo");
    }
    assert_eq!(f.status(parent).await, "todo");
    assert_eq!(f.run_count(parent).await, 0);
}

/// The MCP tool moves a parent the same way and names the sub-tasks moved.
#[tokio::test]
async fn move_task_on_a_parent_queues_its_sub_tasks_and_names_them() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    let result = f
        .move_task(parent, "todo")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let keys = [f.key(subs[0]).await, f.key(subs[1]).await];
    assert_eq!(result["key"], f.key(parent).await, "{result}");
    assert_eq!(result["status"], "todo", "{result}");
    assert_eq!(result["started"], Value::Null, "{result}");
    assert_eq!(result["sub_tasks"], json!(keys), "{result}");
    assert_eq!(result["note"], Value::Null, "{result}");
}

// --- Done when 4: moving the parent to Backlog -----------------------------------------

/// Done when 4: moving a parent to Backlog returns its unstarted sub-tasks,
/// cancelling a queued run, and leaves the started ones; the parent stays In
/// progress and the person is told why.
#[tokio::test]
async fn moving_a_parent_to_backlog_returns_only_its_unstarted_sub_tasks() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web, f.docs]).await;
    let (running, reviewed, queued) = (subs[0], subs[1], subs[2]);
    f.to_do(running).await;
    let claimed = f.claim().await;
    f.put(reviewed, "in_review").await;
    f.to_do(queued).await;
    let queued_run = f.live_run(queued).await.expect("queued, not claimed");
    assert_eq!(f.status(parent).await, "in_progress");
    let key = f.key(parent).await;

    let result = f
        .move_task(parent, "backlog")
        .await
        .unwrap_or_else(|e| panic!("a parent moves to Backlog: {e}"));
    assert_eq!(f.status(queued).await, "backlog", "unstarted, so returned");
    assert_eq!(f.status_of_run(queued_run).await, "cancelled");
    assert_eq!(f.status(running).await, "todo", "started, so left");
    assert_eq!(f.status_of_run(claimed).await, "running");
    assert_eq!(f.status(reviewed).await, "in_review", "left");
    assert_eq!(f.status(parent).await, "in_progress");

    assert_eq!(result["status"], "in_progress", "{result}");
    assert_eq!(
        result["sub_tasks"],
        json!([f.key(queued).await]),
        "{result}"
    );
    let note = result["note"].as_str().unwrap_or_default();
    assert!(
        note.contains(&key)
            && note.contains("In progress")
            && note.contains("its sub-tasks that have started were left where they are"),
        "{result}"
    );
}

/// A parent whose sub-tasks are all queued returns to Backlog with them.
#[tokio::test]
async fn moving_a_queued_parent_to_backlog_returns_it_and_its_sub_tasks() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.move_issue(parent, "todo").await.unwrap();
    let moved = f
        .move_issue(parent, "backlog")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(moved["moveIssue"]["status"], "backlog", "{moved}");
    for sub in &subs {
        assert_eq!(f.status(*sub).await, "backlog");
        assert!(f.live_run(*sub).await.is_none(), "its queued run is gone");
    }
}

// --- Done when 5: the other moves are refused ------------------------------------------

/// Done when 5: In progress, In review, Blocked and Done by hand are refused
/// with a reason, in the app and through the MCP tool, and nothing moves.
#[tokio::test]
async fn moving_a_parent_anywhere_else_by_hand_is_refused_in_the_app_and_through_mcp() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.to_do(subs[0]).await;
    let key = f.key(parent).await;
    for (status, title) in [
        ("in_progress", "In progress"),
        ("in_review", "In review"),
        ("blocked", "Blocked"),
        ("done", "Done"),
    ] {
        let reason =
            format!("so its status follows from them and it cannot be moved to {title} by hand");
        let refusal = f.move_issue(parent, status).await.unwrap_err();
        assert!(
            refusal.contains(&key) && refusal.contains(&reason),
            "the app, {status}: {refusal}"
        );
        let refusal = f.move_task(parent, status).await.unwrap_err();
        assert!(
            refusal.contains(&key) && refusal.contains(&reason),
            "MCP, {status}: {refusal}"
        );
        assert_eq!(f.status(parent).await, "todo", "{status}: unmoved");
        assert_eq!(f.status(subs[0]).await, "todo");
        assert_eq!(f.status(subs[1]).await, "backlog");
    }
}

/// D5: a parent blocked on its own question (an open split, say) is not moved
/// by hand at all.
#[tokio::test]
async fn a_parent_waiting_for_its_own_answer_is_not_moved() {
    let f = fixture().await;
    let (parent, _) = f.parent_of("Checkout", &[f.api, f.web]).await;
    own_block(&f, parent).await;
    let refusal = f.move_issue(parent, "todo").await.unwrap_err();
    assert!(
        refusal.contains(&f.key(parent).await) && refusal.contains("waits for an answer"),
        "{refusal}"
    );
    assert_eq!(f.status(parent).await, "blocked");
}

/// Blocks a task on its own account, as an open split proposal does: Blocked,
/// with the status it left and a pinned question.
async fn own_block(f: &Fixture, task: Uuid) {
    let comment = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'agent', 'Split it in two?', ?)")
        .bind(comment).bind(task).bind(Utc::now().to_rfc3339())
        .execute(&f.engine.db.pool).await.unwrap();
    sqlx::query("update issues set status = 'blocked', status_before_blocked = 'todo', pinned_comment_id = ? where id = ?")
        .bind(comment).bind(task)
        .execute(&f.engine.db.pool).await.unwrap();
}

// --- Done when 6: adding, removing, reordering, cancelling -----------------------------

/// Adding a sub-task to a Done parent takes it back to In progress, its merge
/// date cleared.
#[tokio::test]
async fn a_sub_task_added_to_a_done_parent_reopens_it() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api]).await;
    f.merge(subs[0]).await;
    assert_eq!(f.status(parent).await, "done");

    f.engine
        .create_sub_task(parent, "One more part")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let parent = f.issue(parent).await;
    assert_eq!(parent.status, "in_progress", "one done, one in Backlog");
    assert!(parent.merged_at.is_none(), "no longer merged");
}

/// Linking a queued sub-task to another parent moves both parents.
#[tokio::test]
async fn linking_a_sub_task_elsewhere_moves_both_parents() {
    let f = fixture().await;
    let (from, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    let (to, _) = f.parent_of("Payments", &[f.docs]).await;
    f.to_do(subs[0]).await;
    assert_eq!(f.status(from).await, "todo");

    f.engine.link_sub_task(subs[0], to).await.unwrap();
    assert_eq!(f.status(from).await, "backlog", "only Backlog is left");
    assert_eq!(f.status(to).await, "todo", "it gained a queued sub-task");
}

/// Detaching the only queued sub-task returns its parent to Backlog.
#[tokio::test]
async fn detaching_a_sub_task_moves_its_old_parent() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.to_do(subs[0]).await;
    assert_eq!(f.status(parent).await, "todo");
    f.engine.detach_sub_task(subs[0]).await.unwrap();
    assert_eq!(f.status(parent).await, "backlog");
}

/// Reordering changes nothing the rule reads.
#[tokio::test]
async fn reordering_sub_tasks_leaves_the_parent_where_it_is() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.to_do(subs[1]).await;
    f.engine
        .reorder_sub_tasks(parent, &[subs[1], subs[0]])
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "todo");
}

/// Cancelling the last sub-task that was not in review leaves every
/// unfinished one in review: the parent is In review.
#[tokio::test]
async fn cancelling_a_sub_task_moves_the_parent() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.put(subs[1], "in_review").await;
    f.to_do(subs[0]).await;
    assert_eq!(f.status(parent).await, "in_progress");
    f.engine
        .abandon_issue_as(subs[0], "not needed", None)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "in_review");
}

// --- Done when 8: the board hears it ---------------------------------------------------

/// Done when 8: a sub-task's move announces the parent too, so the board
/// reloads it without a reload by hand.
#[tokio::test]
async fn a_sub_tasks_move_announces_its_parent() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    time::sleep(changes::COALESCE * 3).await;
    let mut events = f.engine.db.changes.subscribe();

    f.to_do(subs[0]).await;
    let seen = settle(&mut events).await;
    assert!(
        seen.iter()
            .any(|c| c.issue_ids.contains(&parent) && c.tables.iter().any(|t| t == "issues")),
        "the parent's row was written and announced: {seen:?}"
    );
}

// --- The rest of the plan --------------------------------------------------------------

/// A reopened sub-task takes a Done parent back to In progress, merge date
/// cleared; the Done parent itself cannot be reopened.
#[tokio::test]
async fn a_reopened_sub_task_takes_a_done_parent_back_and_the_parent_cannot_be_reopened() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.merge(subs[0]).await;
    f.merge(subs[1]).await;
    assert_eq!(f.status(parent).await, "done");

    let refusal = f
        .gql(format!(
            r#"mutation {{ reopenIssue(issueId: "{parent}") {{ id status }} }}"#
        ))
        .await
        .unwrap_err();
    assert!(
        refusal.contains(&f.key(parent).await) && refusal.contains("Reopen a sub-task instead"),
        "{refusal}"
    );
    assert_eq!(f.status(parent).await, "done");

    let sub = subs[1];
    f.gql(format!(
        r#"mutation {{ reopenIssue(issueId: "{sub}") {{ id status }} }}"#
    ))
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let parent = f.issue(parent).await;
    assert_eq!(parent.status, "in_progress", "one done, one reopened");
    assert!(parent.merged_at.is_none());
}

/// D8: a parent blocked because its sub-tasks are is not resumed by an answer
/// on the parent; the refusal says its status follows from them, names the
/// sub-tasks, and changes nothing.
#[tokio::test]
async fn a_parent_blocked_by_its_sub_tasks_cannot_be_resumed() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api]).await;
    f.engine
        .move_to(subs[0], IssueStatus::Blocked)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "blocked");
    let before = f.standing(parent).await;
    let refusal = f
        .gql(format!(
            r#"mutation {{ resumeIssue(issueId: "{parent}", answer: "Go on.") {{ id }} }}"#
        ))
        .await
        .unwrap_err();
    f.assert_refused_for_sub_tasks(&refusal, parent, &subs)
        .await;
    assert_eq!(f.standing(parent).await, before, "nothing changed");
    assert_eq!(f.status(subs[0]).await, "blocked");
}

/// Done when 4: the Resume button sends an empty answer; on a parent blocked
/// by its sub-tasks it is refused with the reason, and nothing changes on the
/// parent or its sub-tasks.
#[tokio::test]
async fn the_resume_button_on_a_parent_blocked_by_its_sub_tasks_is_refused_and_changes_nothing() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web, f.docs]).await;
    f.put(subs[0], "done").await;
    f.engine
        .move_to(subs[1], IssueStatus::Blocked)
        .await
        .unwrap();
    f.engine
        .move_to(subs[2], IssueStatus::Blocked)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "blocked");
    let before = f.standing(parent).await;
    let refusal = f
        .gql(format!(
            r#"mutation {{ resumeIssue(issueId: "{parent}", answer: "") {{ id }} }}"#
        ))
        .await
        .unwrap_err();
    f.assert_refused_for_sub_tasks(&refusal, parent, &subs[1..])
        .await;
    assert_eq!(f.standing(parent).await, before, "nothing changed");
    assert_eq!(f.status(subs[1]).await, "blocked");
    assert_eq!(f.status(subs[2]).await, "blocked");
    assert_eq!(f.run_count(subs[1]).await, 0);
    assert_eq!(f.run_count(subs[2]).await, 0);
}

/// What a refused Resume must leave as it was on a task.
#[derive(Debug, PartialEq)]
struct Standing {
    status: String,
    status_before_blocked: Option<String>,
    pinned_comment_id: Option<Uuid>,
    comments: i64,
    runs: i64,
}

impl Fixture {
    async fn standing(&self, task: Uuid) -> Standing {
        let issue = self.issue(task).await;
        let comments = sqlx::query_scalar("select count(*) from comments where issue_id = ?")
            .bind(task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
        Standing {
            status: issue.status,
            status_before_blocked: issue.status_before_blocked,
            pinned_comment_id: issue.pinned_comment_id,
            comments,
            runs: self.run_count(task).await,
        }
    }

    /// The D3 refusal: the parent's key, why (its status follows from its
    /// sub-tasks), and every blocked sub-task's key.
    async fn assert_refused_for_sub_tasks(&self, refusal: &str, parent: Uuid, blocked: &[Uuid]) {
        assert!(refusal.contains(&self.key(parent).await), "{refusal}");
        assert!(
            refusal.contains("its status follows from them"),
            "{refusal}"
        );
        for sub in blocked {
            assert!(refusal.contains(&self.key(*sub).await), "{refusal}");
        }
    }

    async fn waits_on_sub_tasks(&self, task: Uuid) -> bool {
        let data = self
            .gql(format!(
                r#"{{ issue(id: "{task}") {{ waitsOnSubTasks }} }}"#
            ))
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        data["issue"]["waitsOnSubTasks"]
            .as_bool()
            .unwrap_or_else(|| panic!("no waitsOnSubTasks in {data}"))
    }
}

/// D2: `waitsOnSubTasks` is true exactly for a parent whose Blocked comes from
/// its sub-tasks.
#[tokio::test]
async fn waits_on_sub_tasks_is_true_for_a_parent_blocked_by_its_sub_tasks() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.put(subs[0], "done").await;
    f.engine
        .move_to(subs[1], IssueStatus::Blocked)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "blocked");
    assert!(f.waits_on_sub_tasks(parent).await);
    assert!(!f.waits_on_sub_tasks(subs[1]).await, "a blocked sub-task");
}

/// D2, D4: a parent blocked on its own account waits on itself, not on its
/// sub-tasks.
#[tokio::test]
async fn waits_on_sub_tasks_is_false_for_a_parent_blocked_on_its_own() {
    let f = fixture().await;
    let (parent, _) = f.parent_of("Checkout", &[f.api, f.web]).await;
    own_block(&f, parent).await;
    assert_eq!(f.status(parent).await, "blocked");
    assert!(!f.waits_on_sub_tasks(parent).await);
}

/// D2: a blocked task without sub-tasks, and a parent that is not blocked, do
/// not wait on sub-tasks.
#[tokio::test]
async fn waits_on_sub_tasks_is_false_for_a_plain_blocked_task_and_an_unblocked_parent() {
    let f = fixture().await;
    let plain = f.file("Logo", Some(f.web)).await;
    f.engine.move_to(plain, IssueStatus::Blocked).await.unwrap();
    assert_eq!(f.status(plain).await, "blocked");
    assert!(!f.waits_on_sub_tasks(plain).await);

    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.engine
        .move_to(subs[0], IssueStatus::Blocked)
        .await
        .unwrap();
    assert_ne!(f.status(parent).await, "blocked");
    assert!(!f.waits_on_sub_tasks(parent).await);
}

/// D3: a parent blocked on its own question is left alone by the derivation
/// when a sub-task moves.
#[tokio::test]
async fn a_sub_tasks_move_does_not_unblock_a_parent_waiting_for_its_own_answer() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    own_block(&f, parent).await;
    f.to_do(subs[0]).await;
    let parent = f.issue(parent).await;
    assert_eq!(parent.status, "blocked");
    assert_eq!(parent.status_before_blocked.as_deref(), Some("todo"));
}

/// HUL-172: a sub-task a person moves to Done lets its parent follow.
#[tokio::test]
async fn a_sub_task_moved_to_done_by_hand_lets_the_parent_follow() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api]).await;
    f.put(subs[0], "in_review").await;
    f.published(subs[0]).await;
    f.move_issue(subs[0], "done")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let parent = f.issue(parent).await;
    assert_eq!(parent.status, "done");
    assert!(parent.merged_at.is_some());
}

/// D7: an accepted split leaves the parent in To do until a runner claims a
/// sub-task's run; then it is In progress.
#[tokio::test]
async fn an_accepted_split_leaves_the_parent_in_to_do_until_a_run_is_claimed() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", None).await;
    f.to_do(task).await;
    let run = f.live_run(task).await.expect("the Architect plans it");
    let token = f.run_token(run).await;
    f.call(
        &token,
        "choose_repository",
        json!({"repository": "api", "reason": "The work starts there.",
               "others": [{"repository": "web", "plan": "## Storefront\n\nAccept it in the form.\n", "merge": "before"}]}),
    )
    .await
    .unwrap();
    f.hand_on(run).await;
    assert_eq!(
        f.status(task).await,
        "blocked",
        "a person accepts the split"
    );
    let person = f.person_token().await;
    f.call(&person, "accept_split", json!({"task": f.key(task).await}))
        .await
        .unwrap();
    assert_eq!(f.status(task).await, "todo", "queued, nothing claimed");

    f.claim().await;
    assert_eq!(f.status(task).await, "in_progress");
}

/// D6: a parent's moves are the ones `moveIssue` would accept.
#[tokio::test]
async fn a_parents_moves_are_what_moving_it_would_accept() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    assert_eq!(f.moves(parent).await, ["todo"], "all in Backlog");

    f.to_do(subs[0]).await;
    let mut moves = f.moves(parent).await;
    moves.sort();
    assert_eq!(moves, ["backlog", "todo"], "one queued, one in Backlog");

    f.claim().await;
    f.to_do(subs[1]).await;
    f.claim().await;
    assert!(
        f.moves(parent).await.is_empty(),
        "both started: nothing to queue or return"
    );

    own_block(&f, parent).await;
    assert!(f.moves(parent).await.is_empty(), "it waits for an answer");
}
