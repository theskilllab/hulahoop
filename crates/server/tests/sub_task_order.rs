//! Acceptance tests for "Sub-tasks run in their order, and a parent finishes
//! when its last sub-task merges" (see the task's plan), and for "a hold
//! follows the links, not the repository choice or a first run".
//!
//! The contract these tests fix:
//! - A task is held while a task it comes `after` is unfinished, or while an
//!   unfinished sibling it may share a repository with holds it: the same
//!   repository, or either has none yet. An earlier sibling holds a later
//!   one when it is out of Backlog or has a run, unless only the later one
//!   has a run; a later sibling holds an earlier one only when it has a run
//!   and the earlier one has none. The server starts nothing on a held task,
//!   at any turn, and says nothing about it.
//! - A person's `startRun` passes the hold and lets the task through for
//!   good; a run the server or Lumi started does not. A parent (a task with
//!   sub-tasks) never runs, whoever asks.
//! - A task that finishes releases what waited for it, and a sibling that
//!   chooses another repository releases the ones that waited because it had
//!   none; a parent is Done, with `merged_at`, once every sub-task is finished
//!   and one of them is done.
//! - Cancelling a parent cancels its sub-tasks that have no run.
//! - A sub-task's run input carries `part_of`: the parent's key, title,
//!   description and plan.
//! - A split by repository, once a person accepts it, makes the task a parent
//!   with one sub-task per repository, every one in To do.

use chrono::{Duration, Utc};
use hulahoop_core::{IssueEvent, IssueStatus};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::model::Issue;
use hulahoop_server::services::{ArtifactService, IssueService};
use hulahoop_server::tasks::NewIssue;
use hulahoop_server::{auth, gql};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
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
    let dir = env::temp_dir().join(format!("hulahoop-sub-task-order-{}", Uuid::now_v7()));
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

    /// A parent with one sub-task per entry, in that order, each in the
    /// repository given or in none.
    async fn family(&self, title: &str, repos: &[Option<Uuid>]) -> (Uuid, Vec<Uuid>) {
        let parent = self.file(title, None).await;
        let mut subs = Vec::new();
        for (i, repo) in repos.iter().enumerate() {
            let sub = self.file(&format!("{title} part {}", i + 1), *repo).await;
            self.engine.link_sub_task(sub, parent).await.unwrap();
            subs.push(sub);
        }
        (parent, subs)
    }

    /// The task's planning turn chooses `repository` and hands the task on,
    /// which applies the choice.
    async fn choose_and_hand_on(&self, task: Uuid, repository: &str) {
        let run = self.live_run(task).await.expect("a planning turn runs");
        let token = self.run_token(run).await;
        self.call(
            &token,
            "choose_repository",
            json!({"repository": repository, "reason": "The work is there."}),
        )
        .await
        .unwrap();
        self.hand_on(run).await;
    }

    /// Whether a person's Start let the task through for good.
    async fn let_through(&self, task: Uuid) -> bool {
        sqlx::query_scalar("select let_through_at is not null from issues where id = ?")
            .bind(task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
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

    /// A person's Start in the app.
    async fn start_run(&self, task: Uuid) -> Result<Value, String> {
        self.gql(format!(
            r#"mutation {{ startRun(issueId: "{task}") {{ id }} }}"#
        ))
        .await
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

    /// The run's input (`input.json`), as the runner hands it to the agent.
    async fn input(&self, run: Uuid) -> Value {
        let spec = self.spec(run).await;
        let path = spec["input_path"].as_str().expect("an input path");
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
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

    async fn person_token(&self) -> String {
        let owner = self.engine.db.local_user_id().await.unwrap();
        auth::create_api_token(&self.engine.db, owner, "mcp")
            .await
            .unwrap()
            .1
    }
}

// --- 1. One repository: one at a time, in order -----------------------------------------

/// Done when 1: two sub-tasks in one repository run one after the other in
/// the parent's order; the second starts when the first merges.
#[tokio::test]
async fn two_sub_tasks_in_one_repository_run_one_after_the_other() {
    let f = fixture().await;
    let (_, subs) = f.parent_of("Checkout", &[f.api, f.api]).await;
    let (first, second) = (subs[0], subs[1]);

    f.to_do(first).await;
    assert!(f.live_run(first).await.is_some(), "the first starts");
    f.to_do(second).await;
    assert_eq!(
        f.run_count(second).await,
        0,
        "the second waits while the first is unmerged"
    );
    assert!(
        f.server_comments(second).await.is_empty(),
        "nothing tells a person what it waits for: {:?}",
        f.server_comments(second).await
    );

    f.merge(first).await;
    assert!(
        f.live_run(second).await.is_some(),
        "the second starts once the first has merged: {:?}",
        f.server_comments(second).await
    );
}

/// The order is not a hard dependency (D5): an earlier sibling still in
/// Backlog holds nothing. Once the later one has started, it holds the
/// earlier one in the same repository.
#[tokio::test]
async fn an_earlier_sibling_in_backlog_holds_nothing_and_a_started_one_holds_the_rest() {
    let f = fixture().await;
    let (_, subs) = f.parent_of("Checkout", &[f.api, f.api]).await;
    let (first, second) = (subs[0], subs[1]);

    f.to_do(second).await;
    assert!(
        f.live_run(second).await.is_some(),
        "the first is in Backlog, so the second starts: {:?}",
        f.server_comments(second).await
    );
    f.to_do(first).await;
    assert_eq!(
        f.run_count(first).await,
        0,
        "one at a time in a repository: the started second holds the first"
    );
    f.merge(second).await;
    assert!(f.live_run(first).await.is_some(), "released by the merge");
}

/// D6: two sub-tasks with no repository yet run one at a time too.
#[tokio::test]
async fn two_sub_tasks_with_no_repository_run_one_at_a_time() {
    let f = fixture().await;
    let parent = f.file("Checkout", None).await;
    let first = f.file("Basket", None).await;
    let second = f.file("Payment", None).await;
    f.engine.link_sub_task(first, parent).await.unwrap();
    f.engine.link_sub_task(second, parent).await.unwrap();
    f.to_do(first).await;
    assert!(f.live_run(first).await.is_some());
    f.to_do(second).await;
    assert_eq!(f.run_count(second).await, 0);
}

// --- 1b. The links hold, whatever the repository choice or a first run --------------

/// Done when (HUL hold rule) 1: three sub-tasks with no repository. The first
/// choosing one frees neither of the others; its merge starts the second and
/// not the third.
#[tokio::test]
async fn three_sub_tasks_with_no_repository_keep_their_order_when_the_first_chooses() {
    let f = fixture().await;
    let (_, subs) = f.family("Checkout", &[None, None, None]).await;
    let (first, second, third) = (subs[0], subs[1], subs[2]);

    f.to_do(first).await;
    f.choose_and_hand_on(first, "api").await;
    assert_eq!(
        f.issue(first).await.repo_id,
        Some(f.api),
        "the choice landed"
    );
    f.to_do(second).await;
    f.to_do(third).await;
    assert_eq!(
        f.run_count(second).await,
        0,
        "the second may still choose api, so it waits for the first"
    );
    assert_eq!(f.run_count(third).await, 0, "the third waits too");

    f.merge(first).await;
    assert!(
        f.live_run(second).await.is_some(),
        "the first merged, so the second starts: {:?}",
        f.server_comments(second).await
    );
    assert_eq!(
        f.run_count(third).await,
        0,
        "the third waits for the second"
    );
}

/// A sibling that chooses a repository other than a waiting sibling's frees
/// it at once.
#[tokio::test]
async fn a_sibling_that_chooses_another_repository_frees_the_one_that_waited() {
    let f = fixture().await;
    let (_, subs) = f.family("Checkout", &[None, Some(f.web)]).await;
    let (first, second) = (subs[0], subs[1]);
    f.to_do(first).await;
    assert!(f.live_run(first).await.is_some());
    f.to_do(second).await;
    assert_eq!(
        f.run_count(second).await,
        0,
        "the first has no repository yet and may choose web"
    );

    f.choose_and_hand_on(first, "api").await;
    assert!(
        f.live_run(second).await.is_some(),
        "the first chose api, so the second in web starts: {:?}",
        f.server_comments(second).await
    );
}

/// Done when (HUL hold rule) 2: a sub-task whose first run the server started
/// is still held by an unfinished earlier sibling at its next turn. Nothing
/// is lost: its next turn starts when the sibling merges.
#[tokio::test]
async fn a_server_started_sub_task_is_still_held_by_an_earlier_sibling() {
    let f = fixture().await;
    let (_, subs) = f.parent_of("Checkout", &[f.api, f.api]).await;
    let (first, second) = (subs[0], subs[1]);
    f.to_do(second).await;
    let planning = f
        .live_run(second)
        .await
        .expect("the first is in Backlog, so the server starts the second");
    f.to_do(first).await;
    assert_eq!(f.run_count(first).await, 0, "the started second holds it");
    f.start_run(first)
        .await
        .unwrap_or_else(|e| panic!("a person's Start passes the hold: {e}"));

    f.hand_on(planning).await;
    assert_eq!(f.status(second).await, "in_progress", "the handover stands");
    assert_eq!(
        f.live_run(second).await,
        None,
        "both have runs, so the earlier first goes on alone"
    );
    assert!(
        !f.server_comments(second)
            .await
            .iter()
            .any(|c| c.contains("waits for") || c.contains("none could start")),
        "a held task leaves no comment: {:?}",
        f.server_comments(second).await
    );

    f.merge(first).await;
    assert!(
        f.live_run(second).await.is_some(),
        "released by the merge, its next turn runs: {:?}",
        f.server_comments(second).await
    );
    assert_eq!(f.status(second).await, "in_progress");
}

/// Done when (HUL hold rule) 2, the other half: a sub-task a person started
/// is not held, and its later turns follow.
#[tokio::test]
async fn a_sub_task_a_person_started_is_not_held_by_an_earlier_sibling() {
    let f = fixture().await;
    let (_, subs) = f.parent_of("Checkout", &[f.api, f.api]).await;
    let (first, second) = (subs[0], subs[1]);
    f.to_do(first).await;
    assert!(f.live_run(first).await.is_some());
    f.to_do(second).await;
    assert_eq!(f.run_count(second).await, 0, "held");

    f.start_run(second)
        .await
        .unwrap_or_else(|e| panic!("a person's Start passes the hold: {e}"));
    let planning = f.live_run(second).await.expect("the person's start ran");
    f.hand_on(planning).await;
    assert_eq!(f.status(second).await, "in_progress");
    assert!(
        f.live_run(second).await.is_some(),
        "let through for good, though the first is unmerged: {:?}",
        f.server_comments(second).await
    );
}

/// Only a person's Start lets a task through; the server's does not.
#[tokio::test]
async fn a_persons_start_lets_a_task_through_and_the_servers_does_not() {
    let f = fixture().await;
    let (_, subs) = f.parent_of("Checkout", &[f.api, f.api]).await;
    f.to_do(subs[0]).await;
    assert!(f.live_run(subs[0]).await.is_some(), "the server started it");
    assert!(
        !f.let_through(subs[0]).await,
        "a server start marks nothing"
    );

    f.to_do(subs[1]).await;
    assert!(f.live_run(subs[1]).await.is_none(), "held by the first");
    f.start_run(subs[1])
        .await
        .unwrap_or_else(|e| panic!("a person starts it: {e}"));
    assert!(f.let_through(subs[1]).await, "a person's Start marks it");
}

// --- 2. Different repositories: together ------------------------------------------------

/// Done when 2: two sub-tasks in different repositories can run at the same
/// time, later turns included.
#[tokio::test]
async fn two_sub_tasks_in_different_repositories_run_at_the_same_time() {
    let f = fixture().await;
    let (_, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.to_do(subs[0]).await;
    f.to_do(subs[1]).await;
    assert!(f.live_run(subs[0]).await.is_some());
    assert!(
        f.live_run(subs[1]).await.is_some(),
        "{:?}",
        f.server_comments(subs[1]).await
    );

    let planning = f.live_run(subs[1]).await.unwrap();
    f.hand_on(planning).await;
    assert_eq!(f.status(subs[1]).await, "in_progress");
    assert!(
        f.live_run(subs[1]).await.is_some(),
        "the later one's next turn follows while the earlier one is unmerged: {:?}",
        f.server_comments(subs[1]).await
    );
}

// --- 3. `after` links -------------------------------------------------------------------

/// Done when 3: a task after an unmerged one gets no run, says nothing, and
/// starts when that one merges.
#[tokio::test]
async fn a_task_after_an_unmerged_one_waits_silently_and_starts_when_it_merges() {
    let f = fixture().await;
    let first = f.file("Schema", Some(f.api)).await;
    let later = f.file("Docs for the schema", Some(f.docs)).await;
    f.engine.add_after(later, first).await.unwrap();

    f.to_do(later).await;
    assert_eq!(f.run_count(later).await, 0, "held by the unmerged task");
    assert!(
        f.server_comments(later).await.is_empty(),
        "a held task leaves no comment: {:?}",
        f.server_comments(later).await
    );

    f.merge(first).await;
    assert!(
        f.live_run(later).await.is_some(),
        "released by the merge: {:?}",
        f.server_comments(later).await
    );
}

/// The hold reaches back along `after` links, any number of steps.
#[tokio::test]
async fn an_after_chain_holds_the_last_until_every_task_before_it_finished() {
    let f = fixture().await;
    let a = f.file("A", Some(f.api)).await;
    let b = f.file("B", Some(f.web)).await;
    let c = f.file("C", Some(f.docs)).await;
    f.engine.add_after(b, a).await.unwrap();
    f.engine.add_after(c, b).await.unwrap();
    f.merge(b).await;
    f.to_do(c).await;
    assert_eq!(f.run_count(c).await, 0, "A is still unmerged behind B");
}

/// Done when 3: a person can start a held task anyway, and its later turns
/// follow without another Start.
#[tokio::test]
async fn a_person_starts_a_held_task_and_its_later_turns_follow() {
    let f = fixture().await;
    let first = f.file("Schema", Some(f.api)).await;
    let later = f.file("Docs for the schema", Some(f.docs)).await;
    f.engine.add_after(later, first).await.unwrap();
    f.to_do(later).await;
    assert_eq!(f.run_count(later).await, 0, "held");

    f.start_run(later)
        .await
        .unwrap_or_else(|e| panic!("a person's Start passes the hold: {e}"));
    let planning = f.live_run(later).await.expect("the person's start ran");
    f.hand_on(planning).await;
    assert_eq!(f.status(later).await, "in_progress");
    assert!(
        f.live_run(later).await.is_some(),
        "the next turn follows, though the other task is still unmerged: {:?}",
        f.server_comments(later).await
    );
}

/// Done when (HUL hold rule) 3: an `after` link holds the next turn of a
/// task the server started; its next turn starts when the other task merges.
/// A task a person started is not held (see
/// `a_person_starts_a_held_task_and_its_later_turns_follow`).
#[tokio::test]
async fn a_task_with_a_server_started_run_is_held_by_an_after_link() {
    let f = fixture().await;
    let first = f.file("Schema", Some(f.api)).await;
    let later = f.file("Docs for the schema", Some(f.docs)).await;
    f.to_do(later).await;
    let planning = f.live_run(later).await.expect("nothing holds it yet");
    f.engine.add_after(later, first).await.unwrap();

    f.hand_on(planning).await;
    assert_eq!(f.status(later).await, "in_progress", "the handover stands");
    assert_eq!(
        f.live_run(later).await,
        None,
        "its next turn waits for the task it comes after"
    );

    f.merge(first).await;
    assert!(
        f.live_run(later).await.is_some(),
        "released by the merge: {:?}",
        f.server_comments(later).await
    );
}

/// Removing the `after` link that held a task starts it.
#[tokio::test]
async fn removing_the_link_that_held_a_task_starts_it() {
    let f = fixture().await;
    let first = f.file("Schema", Some(f.api)).await;
    let later = f.file("Docs for the schema", Some(f.docs)).await;
    f.engine.add_after(later, first).await.unwrap();
    f.to_do(later).await;
    assert_eq!(f.run_count(later).await, 0, "held");
    f.engine.remove_after(later, first).await.unwrap();
    assert!(f.live_run(later).await.is_some(), "free now, so it starts");
}

// --- 4. A parent ------------------------------------------------------------------------

/// Done when 4: a parent gets no run. The server's dispatch is silent and a
/// person's Start is refused; a task without sub-tasks starts, so the path
/// exists.
#[tokio::test]
async fn a_parent_gets_no_run_from_the_server_or_a_person() {
    let f = fixture().await;
    let loose = f.file("Loose", None).await;
    f.to_do(loose).await;
    f.end_live_run(loose).await;
    f.start_run(loose)
        .await
        .unwrap_or_else(|e| panic!("a task without sub-tasks starts: {e}"));

    let (parent, _) = f.parent_of("Checkout", &[f.api]).await;
    f.to_do(parent).await;
    assert_eq!(f.run_count(parent).await, 0, "no run on a parent");
    assert!(
        f.server_comments(parent).await.is_empty(),
        "skipped silently: {:?}",
        f.server_comments(parent).await
    );
    let key = f.key(parent).await;
    let refusal = f.start_run(parent).await.unwrap_err();
    assert_eq!(
        refusal,
        format!("{key} has sub-tasks, so no run starts on it. Start one of its sub-tasks.")
    );
    assert_eq!(f.run_count(parent).await, 0);
}

/// Done when 4: a parent is Done, with `merged_at`, when its last sub-task
/// merges, and not before.
#[tokio::test]
async fn a_parent_is_done_when_its_last_sub_task_merges() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;

    f.merge(subs[0]).await;
    assert_eq!(
        f.status(parent).await,
        "in_progress",
        "one sub-task is still open"
    );
    assert!(f.issue(parent).await.merged_at.is_none());

    f.merge(subs[1]).await;
    let finished = f.issue(parent).await;
    assert_eq!(finished.status, "done");
    assert!(finished.merged_at.is_some(), "dated for cost reports");
    assert!(
        f.server_comments(parent)
            .await
            .contains(&"Done: every sub-task has merged or was cancelled.".to_string()),
        "{:?}",
        f.server_comments(parent).await
    );
}

/// D9: a cancelled sub-task counts as finished, but at least one must be done.
#[tokio::test]
async fn a_parent_with_one_merged_and_one_cancelled_sub_task_is_done() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.engine
        .abandon_issue_as(subs[1], "not needed", None)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "backlog");
    f.merge(subs[0]).await;
    assert_eq!(f.status(parent).await, "done");
}

/// D9: a parent whose sub-tasks were all cancelled stays where it is.
#[tokio::test]
async fn a_parent_whose_sub_tasks_were_all_cancelled_stays_where_it_is() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web]).await;
    f.to_do(subs[1]).await;
    f.engine
        .abandon_issue_as(subs[0], "not needed", None)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "todo", "it follows the one left");
    f.engine
        .abandon_issue_as(subs[1], "not needed", None)
        .await
        .unwrap();
    let parent = f.issue(parent).await;
    assert_eq!(parent.status, "todo", "nothing left to follow");
    assert!(parent.merged_at.is_none());
}

// --- 5. A split by repository -----------------------------------------------------------

/// Done when 5: a split across repositories leaves a parent with no
/// repository and one sub-task per repository, the chosen one included and
/// in To do, in merge order.
#[tokio::test]
async fn a_split_across_repositories_leaves_a_parent_with_one_sub_task_per_repository() {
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
    let key = f.key(task).await;
    f.call(&person, "accept_split", json!({"task": key}))
        .await
        .unwrap();

    let parent = f.issue(task).await;
    assert_eq!(parent.repo_id, None, "the parent keeps no repository");
    assert_eq!(f.run_count(task).await, 1, "the parent gets no further run");
    let subs: Vec<(Uuid, Option<Uuid>, String, String, i64)> = sqlx::query_as(
        "select i.id, i.repo_id, i.title, i.status, l.position from issue_links l join issues i on i.id = l.issue_id
          where l.linked_id = ? and l.kind = 'part_of' order by l.position",
    )
    .bind(task)
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    let repos: Vec<Option<Uuid>> = subs.iter().map(|s| s.1).collect();
    assert_eq!(
        repos,
        vec![Some(f.web), Some(f.api)],
        "web merges before api: {subs:?}"
    );
    let own = &subs[1];
    assert_eq!(own.2, "Accept plus signs (api)");
    assert_eq!(own.3, "todo", "the chosen repository's share goes on");
    assert_eq!(subs[0].3, "todo", "every sub-task is in To do");
    let own_body = f.issue(own.0).await.body;
    assert_eq!(
        own_body,
        format!(
            "The part of {} that belongs in `api`. The goal and the plan are the parent's; this run's input carries them as `part_of`.",
            parent.issue_key
        )
    );
}

// --- 6. Run input -----------------------------------------------------------------------

/// Done when 6: a sub-task's run input carries `part_of` with the parent's
/// key, title, description and plan; a task that is no sub-task has none.
#[tokio::test]
async fn a_sub_tasks_run_input_carries_the_parents_goal_and_plan() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api]).await;
    let plan = "# Plan\n\nThe whole checkout, in three parts.\n".to_string();
    let parent_issue = f.issue(parent).await;
    ArtifactService::new(&f.engine.db)
        .store_plan(&parent_issue, plan.clone(), "Architect".into(), true)
        .await
        .unwrap();
    f.to_do(subs[0]).await;
    let run = f.live_run(subs[0]).await.expect("the sub-task runs");
    let spec = f.input(run).await;
    assert_eq!(
        spec["part_of"],
        json!({
            "key": parent_issue.issue_key,
            "title": "Checkout",
            "body": "The part about Checkout.",
            "plan": plan,
        }),
        "{spec}"
    );

    let loose = f.file("Loose", Some(f.web)).await;
    f.to_do(loose).await;
    let run = f.live_run(loose).await.unwrap();
    let spec = f.input(run).await;
    assert!(spec["part_of"].is_null(), "{spec}");
}

// --- 7. Cancelling a parent -------------------------------------------------------------

/// Done when 7: cancelling a parent cancels its sub-tasks with no run and
/// leaves the ones that started.
#[tokio::test]
async fn cancelling_a_parent_cancels_only_its_sub_tasks_that_have_not_started() {
    let f = fixture().await;
    let (parent, subs) = f.parent_of("Checkout", &[f.api, f.web, f.docs]).await;
    let (started, waiting, merged) = (subs[0], subs[1], subs[2]);
    f.to_do(started).await;
    assert!(f.live_run(started).await.is_some());
    f.to_do(merged).await;
    f.merge(merged).await;
    let key = f.key(parent).await;

    f.engine
        .abandon_issue_as(parent, "not wanted", None)
        .await
        .unwrap();
    assert_eq!(f.status(parent).await, "cancelled");
    let waiting_issue = f.issue(waiting).await;
    assert_eq!(waiting_issue.status, "cancelled");
    assert_eq!(
        waiting_issue.abandon_reason.as_deref(),
        Some(format!("its parent {key} was cancelled").as_str())
    );
    assert!(
        f.server_comments(waiting)
            .await
            .contains(&format!("Cancelled with its parent {key}.")),
        "{:?}",
        f.server_comments(waiting).await
    );
    assert_eq!(f.status(started).await, "todo", "a started one is left");
    assert!(f.live_run(started).await.is_some());
    assert_eq!(f.status(merged).await, "done");
}

// --- Sub-tasks or a pull request, never both (D10) --------------------------------------

/// A task with a pull request or a live run cannot be given sub-tasks; a
/// plain task can, so the path exists.
#[tokio::test]
async fn a_task_with_a_pull_request_or_a_live_run_cannot_have_sub_tasks() {
    let f = fixture().await;
    let plain = f.file("Plain", None).await;
    f.engine
        .create_sub_task(plain, "A part")
        .await
        .unwrap_or_else(|e| panic!("a plain task takes a sub-task: {e}"));

    let with_pr = f.file("Has a pull request", Some(f.api)).await;
    sqlx::query(
        "update issues set pr_number = 7, pr_url = 'https://github.com/o/r/pull/7' where id = ?",
    )
    .bind(with_pr)
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    let key = f.key(with_pr).await;
    let loose = f.file("Loose", Some(f.web)).await;
    let Err(refusal) = f.engine.link_sub_task(loose, with_pr).await else {
        panic!("{key} has a pull request and took a sub-task");
    };
    let refusal = refusal.to_string();
    assert_eq!(
        refusal,
        format!("{key} has a pull request; a task with a pull request cannot have sub-tasks")
    );

    let running = f.file("Running", Some(f.docs)).await;
    f.to_do(running).await;
    assert!(f.live_run(running).await.is_some());
    let key = f.key(running).await;
    let person = f.person_token().await;
    let refusal = f
        .call(
            &person,
            "create_sub_task",
            json!({"task": key, "title": "A part"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        refusal,
        format!("a run is live on {key}; cancel it or let it finish before giving it sub-tasks")
    );
}
