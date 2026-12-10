//! Acceptance tests for "a sub-task that is too big splits into siblings under
//! the same parent" (see the task's plan, D1 to D17, and its tests 13 to 21).
//!
//! The contract these tests fix:
//! - A planning turn on a sub-task B of a parent P may call `propose_split`.
//!   The proposal is pinned and shown like any other; a person accepts or
//!   rejects it.
//! - Accepting files the entries as siblings of B under P, in B's place: B is
//!   the first piece (it keeps its id, key and runs; its title and description
//!   narrow to entry 1), the other pieces are new tasks placed right after it.
//!   No task ever has a parent that has a parent.
//! - The pieces take the status B returns to, so the sibling hold makes them
//!   run in order and makes later siblings wait for all of them; a task linked
//!   `after` B is linked `after` every piece.
//! - B's original title and description are kept in a Server comment on B
//!   that names every piece; each new piece's comment names B and P.
//! - B's planner is resumed with an answer telling it to plan the first piece.
//! - Rejecting changes nothing; started work, a cap of 8 unfinished
//!   sub-tasks and an entry 1 in another repository are refused.

use chrono::{Duration, Utc};
use hulahoop_core::{IssueEvent, IssueStatus};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::model::Issue;
use hulahoop_server::services::{IssueService, RunService};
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

const B_TITLE: &str = "Accept the plus sign";
const B_BODY: &str = "Accept `+` in emails, from the form to the database.";
const PIECE_ONE: &str = "Parse the plus sign";
const PIECE_ONE_PLAN: &str = "## Parse\n\nAccept `+` in the email parser.\n";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    architect: Uuid,
    /// Project "Shop": `api` and `docs`.
    shop: Uuid,
    api: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-sub-task-splits-{}", Uuid::now_v7()));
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
    let (api, docs) = (Uuid::now_v7(), Uuid::now_v7());
    for (minute, id, name) in [(0, api, "api"), (1, docs, "docs")] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, description, created_at, onboarded_at) values (?,?,?,?,'main','1','A repository.',?, '2026-01-01T00:00:00Z')")
            .bind(id).bind(shop).bind(name).bind(format!("/srv/{name}"))
            .bind(then + Duration::minutes(minute))
            .execute(&db.pool).await.unwrap();
    }
    let (architect, developer) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [(architect, "Architect"), (developer, "Developer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        for repo in [api, docs] {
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
        architect,
        shop,
        api,
    }
}

/// A parent P whose sub-tasks are A, B and C, with A merged and B's
/// Architect planning.
struct Family {
    parent: Uuid,
    a: Uuid,
    b: Uuid,
    c: Uuid,
    /// B's planning run.
    b_run: Uuid,
}

impl Fixture {
    /// A task of Shop with no repository, high priority.
    async fn file(&self, title: &str, body: &str) -> Uuid {
        let task = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                priority: Some("high".into()),
                title: title.into(),
                body: body.into(),
                ..NewIssue::default()
            })
            .await
            .unwrap()
            .id;
        sqlx::query("update issues set repo_id = null where id = ?")
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        task
    }

    async fn issue(&self, task: Uuid) -> Issue {
        IssueService::new(&self.engine.db).get(task).await.unwrap()
    }

    async fn key(&self, task: Uuid) -> String {
        self.issue(task).await.issue_key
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

    async fn person_token(&self) -> String {
        let owner = self.engine.db.local_user_id().await.unwrap();
        auth::create_api_token(&self.engine.db, owner, "mcp")
            .await
            .unwrap()
            .1
    }

    /// `tools/call`: `Ok(json of the text block)` or `Err(the refusal's text)`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({"name": tool, "arguments": arguments});
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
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
            return Err(body["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_string());
        }
        let result = &body["result"];
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if result["isError"] == true {
            return Err(text);
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| panic!("{tool}: not JSON: {text}")))
    }

    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        self.call(bearer, tool, arguments.clone())
            .await
            .unwrap_or_else(|refusal| panic!("{tool} {arguments} was refused: {refusal}"))
    }

    async fn person(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let token = self.person_token().await;
        self.call(&token, tool, arguments).await
    }

    async fn propose(&self, run: Uuid, sub_tasks: Value) -> Result<Value, String> {
        let token = self.run_token(run).await;
        self.call(
            &token,
            "propose_split",
            json!({"sub_tasks": sub_tasks, "reason": "The parts ship apart."}),
        )
        .await
    }

    /// Ends a planning turn with `done` and a plan.
    async fn hand_on(&self, run: Uuid) {
        let token = self.run_token(run).await;
        self.ok(&token, "record_verdict", json!({"verdict": "done"}))
            .await;
        let status = self
            .http
            .post(format!("{}/internal/runs/{run}/complete", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&json!({"status": "succeeded", "body": "Planned it.", "plan": "# Plan\n\nDo it.\n"}))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 200);
    }

    /// A planning turn on `task` proposes `sub_tasks` and hands on.
    async fn propose_and_hand_on(&self, run: Uuid, sub_tasks: Value) {
        self.propose(run, sub_tasks.clone())
            .await
            .unwrap_or_else(|refusal| panic!("{sub_tasks} was refused: {refusal}"));
        self.hand_on(run).await;
    }

    async fn accept(&self, task: Uuid) -> Value {
        let key = self.key(task).await;
        self.person("accept_split", json!({"task": key}))
            .await
            .unwrap_or_else(|refusal| panic!("accept_split was refused: {refusal}"))
    }

    /// The parent's sub-tasks in their order.
    async fn sub_tasks(&self, parent: Uuid) -> Vec<Uuid> {
        sqlx::query_scalar(
            "select issue_id from issue_links where linked_id = ? and kind = 'part_of' order by position, created_at, issue_id",
        )
        .bind(parent)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    async fn proposals(&self, task: Uuid) -> Vec<String> {
        sqlx::query_scalar(
            "select state from split_proposals where issue_id = ? order by created_at",
        )
        .bind(task)
        .fetch_all(&self.engine.db.pool)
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

    /// `(kind, linked_id)` of every link from `task`, sorted.
    async fn links_from(&self, task: Uuid) -> Vec<(String, Uuid)> {
        sqlx::query_as(
            "select kind, linked_id from issue_links where issue_id = ? order by kind, linked_id",
        )
        .bind(task)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// Every link row of the workspace, in a stable order.
    async fn all_links(&self) -> Vec<(Uuid, Uuid, String, Option<i64>)> {
        sqlx::query_as(
            "select issue_id, linked_id, kind, position from issue_links order by issue_id, linked_id, kind",
        )
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// Each sub-task of `parent` with its title, body and status, every link
    /// row and the number of tasks.
    #[allow(clippy::type_complexity)]
    async fn snapshot(
        &self,
        parent: Uuid,
    ) -> (
        Vec<(Uuid, String, String, String)>,
        Vec<(Uuid, Uuid, String, Option<i64>)>,
        i64,
    ) {
        let mut rows = vec![];
        for sub in self.sub_tasks(parent).await {
            let issue = self.issue(sub).await;
            rows.push((sub, issue.title, issue.body, issue.status));
        }
        (rows, self.all_links().await, self.task_count().await)
    }

    async fn task_count(&self) -> i64 {
        sqlx::query_scalar("select count(*) from issues where project_id = ?")
            .bind(self.shop)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn gql(&self, query: String) -> Value {
        let owner = self.engine.db.local_user_id().await.unwrap();
        let request = async_graphql::Request::new(query).data(CurrentUser { id: owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()
    }

    /// Merges a task as every merge path ends: its run is over, it sits in In
    /// review, and the merge event moves it to Done and releases what waited.
    async fn merge(&self, task: Uuid) {
        sqlx::query("update runs set status = 'succeeded' where issue_id = ? and status in ('queued', 'running')")
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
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

    /// A parent split into `entries` and accepted; returns it and its
    /// sub-tasks in order.
    async fn parent_of(&self, entries: Value) -> (Uuid, Vec<Uuid>) {
        let parent = self.file("Emails with a plus sign", "Accept `+`.").await;
        self.engine
            .move_to(parent, IssueStatus::Todo)
            .await
            .unwrap();
        let run = self.live_run(parent).await.expect("P's Architect");
        self.propose_and_hand_on(run, entries).await;
        self.accept(parent).await;
        let subs = self.sub_tasks(parent).await;
        (parent, subs)
    }

    /// P with A, B, C in `api` (C as given), A merged and B's Architect
    /// planning.
    async fn family_with(&self, c: Value) -> Family {
        let (parent, subs) = self
            .parent_of(json!([
                {"title": "Store the plus sign", "plan": "Store `+`.", "repository": "api"},
                {"title": B_TITLE, "plan": B_BODY, "repository": "api"},
                c
            ]))
            .await;
        let (a, b, c) = (subs[0], subs[1], subs[2]);
        self.merge(a).await;
        let b_run = self.live_run(b).await.expect("B's planning turn starts");
        assert_eq!(
            RunService::new(&self.engine.db)
                .get(b_run)
                .await
                .unwrap()
                .agent_id,
            self.architect
        );
        Family {
            parent,
            a,
            b,
            c,
            b_run,
        }
    }

    async fn family(&self) -> Family {
        self.family_with(
            json!({"title": "Show the plus sign", "plan": "Show `+`.", "repository": "api"}),
        )
        .await
    }

    /// B's planning turn proposes [`three_pieces`] and hands on.
    async fn b_proposes(&self, family: &Family) {
        self.propose_and_hand_on(family.b_run, three_pieces()).await;
        assert_eq!(self.issue(family.b).await.status, "blocked");
    }
}

/// Three pieces of B, all in `api`.
fn three_pieces() -> Value {
    json!([
        {"title": PIECE_ONE, "plan": PIECE_ONE_PLAN, "repository": "api"},
        {"title": "Store the parsed address", "plan": "## Store\n\nKeep it.\n", "repository": "api"},
        {"title": "Validate in the form", "plan": "## Form\n\nAllow it.\n", "repository": "api"}
    ])
}

/// The pieces filed after B: P's sub-tasks that are none of A, B, C.
fn new_pieces(order: &[Uuid], family: &Family) -> Vec<Uuid> {
    order
        .iter()
        .copied()
        .filter(|id| ![family.a, family.b, family.c].contains(id))
        .collect()
}

// --- Done when 1: proposing ----------------------------------------------------------

/// A sub-task's planning turn can propose a split; the proposal is pinned,
/// blocks B and is read like any other.
#[tokio::test]
async fn a_sub_tasks_planning_turn_proposes_a_split_shown_like_any_other() {
    let f = fixture().await;
    let family = f.family().await;
    let answer = f
        .propose(family.b_run, three_pieces())
        .await
        .unwrap_or_else(|refusal| panic!("a sub-task's split is refused: {refusal}"));
    assert_eq!(answer["recorded"], "split", "{answer}");
    assert_eq!(answer["sub_tasks"], 3, "{answer}");
    f.hand_on(family.b_run).await;

    let b = f.issue(family.b).await;
    assert_eq!(b.status, "blocked", "a person decides");
    assert!(b.pinned_comment_id.is_some(), "the proposal is pinned");
    assert_eq!(f.proposals(family.b).await, ["open"]);
    let data = f
        .gql(format!(
            r#"{{ issue(id: "{}") {{ splitProposal {{ subTasks {{ position title repository }} }} }} }}"#,
            family.b
        ))
        .await;
    let listed = &data["issue"]["splitProposal"]["subTasks"];
    assert_eq!(listed[0]["title"], PIECE_ONE, "{data}");
    assert_eq!(listed[2]["position"], 3, "{data}");
    let read = f
        .person("read_split", json!({"task": f.key(family.b).await}))
        .await
        .unwrap();
    assert_eq!(read["state"], "open", "{read}");
}

// --- Done when 2 and 5: the order after the accept ------------------------------------

/// Test 13: the order is A, B, K2, K3, C; B keeps its id, key and runs and
/// narrows to entry 1; the pieces carry P's project and priority; no task has
/// a parent with a parent.
#[tokio::test]
async fn accepting_files_the_pieces_in_bs_place_with_b_first() {
    let f = fixture().await;
    let family = f.family().await;
    let key_before = f.key(family.b).await;
    let runs_before = f.run_count(family.b).await;
    f.b_proposes(&family).await;
    let accepted = f.accept(family.b).await;

    let order = f.sub_tasks(family.parent).await;
    assert_eq!(order.len(), 5, "{accepted}");
    let pieces = new_pieces(&order, &family);
    assert_eq!(pieces.len(), 2, "two new tasks: {accepted}");
    assert_eq!(
        order,
        [family.a, family.b, pieces[0], pieces[1], family.c],
        "A, B1, B2, B3, C"
    );

    let b = f.issue(family.b).await;
    assert_eq!(b.issue_key, key_before, "B keeps its key");
    assert_eq!(b.title, PIECE_ONE, "B narrows to entry 1");
    assert_eq!(b.body, PIECE_ONE_PLAN);
    assert!(
        f.run_count(family.b).await >= runs_before,
        "B keeps its runs"
    );
    let parent = f.issue(family.parent).await;
    for (piece, title) in pieces
        .iter()
        .zip(["Store the parsed address", "Validate in the form"])
    {
        let issue = f.issue(*piece).await;
        assert_eq!(issue.title, title);
        assert_eq!(issue.project_id, Some(f.shop));
        assert_eq!(issue.repo_id, Some(f.api));
        assert_eq!(issue.priority, parent.priority, "{title}: P's priority");
    }

    let nested: i64 = sqlx::query_scalar(
        "select count(*) from issue_links c join issue_links p on p.issue_id = c.linked_id
          where c.kind = 'part_of' and p.kind = 'part_of'",
    )
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(nested, 0, "no parent has a parent");
    assert_eq!(
        f.links_from(family.b).await,
        [("part_of".to_string(), family.parent)],
        "B stays a sub-task of P and has no sub-task"
    );

    assert_eq!(
        accepted["part_of"],
        f.key(family.parent).await.as_str(),
        "{accepted}"
    );
    let mut keys = vec![f.key(family.b).await];
    for piece in &pieces {
        keys.push(f.key(*piece).await);
    }
    let listed: Vec<String> = accepted["sub_tasks"]
        .as_array()
        .unwrap_or_else(|| panic!("{accepted}"))
        .iter()
        .map(|sub| sub["key"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(listed, keys, "every piece in order, B first: {accepted}");
    assert_eq!(accepted["cancelled"], json!([]), "{accepted}");
    assert_eq!(f.proposals(family.b).await, ["accepted"]);
}

// --- Done when 3 and 4: the pieces run in order ---------------------------------------

/// Test 14: the pieces take B's returned status and wait; B is planned again
/// with the server's answer; merging each piece starts the next, and C only
/// after the last. Nobody moves a task by hand.
#[tokio::test]
async fn the_pieces_run_in_order_and_c_waits_for_all_of_them() {
    let f = fixture().await;
    let family = f.family().await;
    f.b_proposes(&family).await;
    assert_eq!(f.run_count(family.c).await, 0, "C waits for B");
    f.accept(family.b).await;

    let order = f.sub_tasks(family.parent).await;
    let pieces = new_pieces(&order, &family);
    assert_eq!(pieces.len(), 2, "{order:?}");
    let (k2, k3) = (pieces[0], pieces[1]);
    for piece in [k2, k3] {
        assert_eq!(f.issue(piece).await.status, "todo", "B's returned status");
        assert_eq!(f.run_count(piece).await, 0, "held by B");
    }
    assert_eq!(f.run_count(family.c).await, 0);

    let again = f.live_run(family.b).await.expect("B is planned again");
    assert_ne!(again, family.b_run);
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(again)
            .await
            .unwrap()
            .agent_id,
        f.architect
    );
    let input = f.input(again).await;
    let answer = input["blocked_answer"]["answer"]
        .as_str()
        .unwrap_or_else(|| panic!("no blocked_answer: {}", input["blocked_answer"]));
    let (k2_key, k3_key, p_key) = (f.key(k2).await, f.key(k3).await, f.key(family.parent).await);
    for phrase in [
        format!("This task is now the first piece: \"{PIECE_ONE}\""),
        format!("The other pieces are {k2_key} and {k3_key}, filed after it under {p_key}"),
        "Write the plan for this piece only".to_string(),
    ] {
        assert!(
            answer.contains(&phrase),
            "{phrase:?} missing from: {answer}"
        );
    }

    f.merge(family.b).await;
    assert!(f.live_run(k2).await.is_some(), "B merged: K2 starts");
    assert_eq!(f.run_count(k3).await, 0);
    assert_eq!(f.run_count(family.c).await, 0);
    f.merge(k2).await;
    assert!(f.live_run(k3).await.is_some(), "K2 merged: K3 starts");
    assert_eq!(f.run_count(family.c).await, 0);
    f.merge(k3).await;
    assert!(
        f.live_run(family.c).await.is_some(),
        "the last piece merged: C starts"
    );
}

/// Test 15: C in another repository, `after` B, is `after` every piece and
/// starts only when the last piece is merged.
#[tokio::test]
async fn a_task_after_b_waits_for_every_piece() {
    let f = fixture().await;
    let family = f
        .family_with(json!({"title": "Document the plus sign", "plan": "Say it.", "repository": "docs", "after": "2"}))
        .await;
    assert_eq!(f.run_count(family.c).await, 0, "C is after B");
    f.b_proposes(&family).await;
    f.accept(family.b).await;

    let pieces = new_pieces(&f.sub_tasks(family.parent).await, &family);
    let (k2, k3) = (pieces[0], pieces[1]);
    let links = f.links_from(family.c).await;
    for waited in [family.b, k2, k3] {
        assert!(
            links.contains(&("after".to_string(), waited)),
            "C waits for {waited}: {links:?}"
        );
    }
    f.merge(family.b).await;
    assert_eq!(f.run_count(family.c).await, 0);
    f.merge(k2).await;
    assert_eq!(f.run_count(family.c).await, 0);
    f.merge(k3).await;
    assert!(f.live_run(family.c).await.is_some(), "every piece merged");
}

// --- Done when 6: what is kept --------------------------------------------------------

/// Test 16: B's comment keeps the old title and description and names every
/// piece and P; each new piece names B and P.
#[tokio::test]
async fn b_keeps_its_original_text_and_every_piece_names_where_it_came_from() {
    let f = fixture().await;
    let family = f.family().await;
    f.b_proposes(&family).await;
    f.accept(family.b).await;

    let pieces = new_pieces(&f.sub_tasks(family.parent).await, &family);
    let (b_key, p_key) = (f.key(family.b).await, f.key(family.parent).await);
    let (k2_key, k3_key) = (f.key(pieces[0]).await, f.key(pieces[1]).await);
    let comments = f.server_comments(family.b).await;
    let kept = comments
        .iter()
        .find(|c| c.contains(B_BODY))
        .unwrap_or_else(|| panic!("B's original description is gone: {comments:?}"));
    assert!(kept.contains(B_TITLE), "{kept}");
    assert!(
        kept.contains(&format!(
            "accepted the split of this task into {b_key}, {k2_key} and {k3_key}, in that order under {p_key}"
        )),
        "{kept}"
    );
    assert!(kept.contains("This task is now the first piece"), "{kept}");
    for piece in pieces {
        let said = f.server_comments(piece).await;
        assert!(
            said.iter()
                .any(|c| c.contains(&format!("Split from {b_key}"))
                    && c.contains(&format!("Part of {p_key}."))),
            "{said:?}"
        );
    }
}

// --- Done when 7: rejecting -------------------------------------------------------------

/// Test 17: rejecting leaves every sibling and link as it was, and B's
/// planner reads the reason.
#[tokio::test]
async fn rejecting_a_sub_tasks_split_changes_nothing() {
    let f = fixture().await;
    let family = f.family().await;
    f.b_proposes(&family).await;
    let before = f.snapshot(family.parent).await;
    let reason = "Keep it as one pull request.";
    f.person(
        "reject_split",
        json!({"task": f.key(family.b).await, "reason": reason}),
    )
    .await
    .unwrap();

    let after = f.snapshot(family.parent).await;
    assert_eq!(after.0.len(), before.0.len());
    for (was, is) in before.0.iter().zip(&after.0) {
        let status_kept = was.3 == is.3 || was.0 == family.b;
        assert!(
            was.0 == is.0 && was.1 == is.1 && was.2 == is.2 && status_kept,
            "{was:?} became {is:?}"
        );
    }
    assert_eq!(after.1, before.1, "the links are as they were");
    assert_eq!(after.2, before.2, "no task is created");
    let again = f.live_run(family.b).await.expect("B's planner runs again");
    let input = f.input(again).await;
    assert!(
        input["blocked_answer"]["answer"]
            .as_str()
            .is_some_and(|answer| answer.contains(reason)),
        "{}",
        input["blocked_answer"]
    );
}

// --- Done when 8: refusals --------------------------------------------------------------

/// Test 18: started work, the cap of unfinished sub-tasks and entry 1 in
/// another repository than B's are refused at the call, with the reason.
#[tokio::test]
async fn a_sub_tasks_split_is_refused_with_the_reason() {
    let f = fixture().await;
    let family = f.family().await;
    let (b_key, p_key) = (f.key(family.b).await, f.key(family.parent).await);

    let eight: Vec<Value> = (0..8)
        .map(|i| json!({"title": format!("Piece {i}"), "plan": "Do it.", "repository": "api"}))
        .collect();
    let refusal = f.propose(family.b_run, json!(eight)).await.unwrap_err();
    assert!(
        refusal.contains(&format!(
            "{p_key} can have at most 8 unfinished sub-tasks and has 1 besides {b_key}, so propose at most 7"
        )),
        "{refusal}"
    );

    let mut docs_first = three_pieces();
    docs_first[0]["repository"] = json!("docs");
    let refusal = f.propose(family.b_run, docs_first).await.unwrap_err();
    assert!(
        refusal.contains(&format!(
            "the first piece is {b_key} itself, which works in `api`; put the piece for `api` first"
        )),
        "{refusal}"
    );

    f.propose(family.b_run, three_pieces())
        .await
        .unwrap_or_else(|refusal| panic!("a valid split is refused: {refusal}"));

    sqlx::query(
        "update issues set pr_number = 7, pr_url = 'https://example.com/pr/7' where id = ?",
    )
    .bind(family.b)
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    let refusal = f.propose(family.b_run, three_pieces()).await.unwrap_err();
    assert!(refusal.contains("has a pull request"), "{refusal}");
    sqlx::query("update issues set pr_number = null, pr_url = null where id = ?")
        .bind(family.b)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();

    sqlx::query("update runs set repo_id = ?, head_bookmark = 'issue/x/head/1' where id = ?")
        .bind(f.api)
        .bind(family.b_run)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let refusal = f.propose(family.b_run, three_pieces()).await.unwrap_err();
    assert!(refusal.contains("already wrote to a checkout"), "{refusal}");
    assert!(f.proposals(family.b).await.is_empty());
}

/// Test 18, D11: `choose_repository` with `others` on a sub-task points to
/// `propose_split`.
#[tokio::test]
async fn choose_repository_with_others_on_a_sub_task_points_to_propose_split() {
    let f = fixture().await;
    let family = f.family().await;
    sqlx::query("update issues set repo_id = null where id = ?")
        .bind(family.b)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let token = f.run_token(family.b_run).await;
    let refusal = f
        .call(
            &token,
            "choose_repository",
            json!({
                "repository": "api",
                "reason": "The work starts there.",
                "others": [{"repository": "docs", "plan": "Say it.", "merge": "after"}]
            }),
        )
        .await
        .unwrap_err();
    let (b_key, p_key) = (f.key(family.b).await, f.key(family.parent).await);
    assert!(
        refusal.contains(&format!(
            "{b_key} is a sub-task of {p_key}; to split it across repositories call propose_split and name each piece's repository"
        )),
        "{refusal}"
    );
}

// --- Done when 9: the parent's status ----------------------------------------------------

/// Test 19: P is Blocked (derived, nothing to restore) while its only
/// unfinished sub-task waits on the proposal, and follows the new family once
/// it is accepted.
#[tokio::test]
async fn the_parents_status_follows_the_split() {
    let f = fixture().await;
    let (parent, subs) = f
        .parent_of(json!([
            {"title": "Store the plus sign", "plan": "Store `+`.", "repository": "api"},
            {"title": B_TITLE, "plan": B_BODY, "repository": "api"}
        ]))
        .await;
    f.merge(subs[0]).await;
    let b_run = f.live_run(subs[1]).await.expect("B's planning turn");
    f.propose_and_hand_on(b_run, three_pieces()).await;
    let waiting = f.issue(parent).await;
    assert_eq!(
        waiting.status, "blocked",
        "its only open sub-task is blocked"
    );
    assert_eq!(waiting.status_before_blocked, None, "a derived block");

    f.accept(subs[1]).await;
    let after = f.issue(parent).await;
    assert_eq!(
        after.status, "in_progress",
        "A is finished and B, K2 and K3 are in To do"
    );
    assert_eq!(after.pinned_comment_id, None);
}

/// Test 19: a P blocked on its own account keeps its block and its pin.
#[tokio::test]
async fn a_parent_blocked_on_its_own_keeps_its_block_through_the_split() {
    let f = fixture().await;
    let family = f.family().await;
    f.b_proposes(&family).await;
    let comment = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'agent', 'Which one first?', ?)")
        .bind(comment).bind(family.parent).bind(Utc::now().to_rfc3339())
        .execute(&f.engine.db.pool).await.unwrap();
    sqlx::query("update issues set status = 'blocked', status_before_blocked = 'todo', pinned_comment_id = ? where id = ?")
        .bind(comment).bind(family.parent)
        .execute(&f.engine.db.pool).await.unwrap();

    f.accept(family.b).await;
    assert_eq!(
        f.sub_tasks(family.parent).await.len(),
        5,
        "the split went through"
    );
    let parent = f.issue(family.parent).await;
    assert_eq!(parent.status, "blocked");
    assert_eq!(parent.status_before_blocked.as_deref(), Some("todo"));
    assert_eq!(parent.pinned_comment_id, Some(comment));
}

// --- The ways in, retries and a second split -------------------------------------------

/// Test 20: a typed "accept_split" takes the same path; B's planner reads the
/// server's answer, not the person's words; accepting again creates nothing.
#[tokio::test]
async fn a_typed_accept_takes_the_same_path_and_a_second_accept_creates_nothing() {
    let f = fixture().await;
    let family = f.family().await;
    f.b_proposes(&family).await;
    let result = f
        .person(
            "answer_question",
            json!({"task": f.key(family.b).await, "answer": "accept_split"}),
        )
        .await
        .unwrap();
    assert_eq!(result["split"], "accepted", "{result}");

    let order = f.sub_tasks(family.parent).await;
    assert_eq!(order.len(), 5, "{order:?}");
    assert_eq!(order[1], family.b);
    assert_eq!(f.issue(family.b).await.title, PIECE_ONE);
    let again = f.live_run(family.b).await.expect("B is planned again");
    let input = f.input(again).await;
    let answer = input["blocked_answer"]["answer"]
        .as_str()
        .unwrap_or_default();
    assert!(
        answer.contains("This task is now the first piece"),
        "the planner reads the server's answer: {}",
        input["blocked_answer"]
    );

    let tasks = f.task_count().await;
    let _ = f
        .person("accept_split", json!({"task": f.key(family.b).await}))
        .await;
    assert_eq!(f.task_count().await, tasks, "no piece is created twice");
    assert_eq!(f.sub_tasks(family.parent).await, order);
}

/// Test 21: a piece's own planning turn splits again, into siblings under P.
#[tokio::test]
async fn a_piece_can_split_again_into_siblings_under_the_same_parent() {
    let f = fixture().await;
    let family = f.family().await;
    f.b_proposes(&family).await;
    f.accept(family.b).await;
    let pieces = new_pieces(&f.sub_tasks(family.parent).await, &family);
    let (k2, k3) = (pieces[0], pieces[1]);

    f.merge(family.b).await;
    let k2_run = f.live_run(k2).await.expect("K2's planning turn");
    f.propose_and_hand_on(
        k2_run,
        json!([
            {"title": "Store the local part", "plan": "Keep it.", "repository": "api"},
            {"title": "Store the domain", "plan": "Keep it too.", "repository": "api"}
        ]),
    )
    .await;
    f.accept(k2).await;

    let order = f.sub_tasks(family.parent).await;
    assert_eq!(order.len(), 6, "{order:?}");
    assert_eq!(&order[..3], [family.a, family.b, k2]);
    assert_eq!(order[4], k3);
    assert_eq!(order[5], family.c);
    assert_eq!(f.issue(order[3]).await.title, "Store the domain");
    assert_eq!(
        f.links_from(order[3])
            .await
            .iter()
            .filter(|l| l.0 == "part_of")
            .count(),
        1
    );
    assert!(f.sub_tasks(k2).await.is_empty(), "K2 has no sub-task");
}
