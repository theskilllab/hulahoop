//! Acceptance tests for "work that spans repositories is split into linked
//! tasks, one per repository" (see the task's plan, and the comment that made
//! the links general).
//!
//! The contract these tests fix:
//! - `choose_repository` takes an optional `others`: a list of
//!   `{ repository, plan, merge: "before"|"after", title? }`. The call only
//!   records; nothing exists until the turn hands the task on.
//! - A split is a proposal a person accepts (`accept_split`), the same one a
//!   planning turn makes with `propose_split`. Once accepted, the task is a
//!   parent with no repository and Hulahoop files one sub-task per
//!   repository, the chosen one included: same project, milestone and
//!   priority, repository set. Another repository's sub-task has the plan
//!   part as its description. Every sub-task is in To do; each after the
//!   first is held by its `after` link until the one before it merges.
//! - Order (D3): `before` entries in the order given, then the chosen
//!   repository's sub-task, then the `after` entries in the order given.
//!   Positions count from 1.
//! - The tasks are linked by a general link between two tasks, stored in
//!   `issue_links (issue_id, linked_id, kind, created_at)` with two kinds:
//!   `after` ("issue_id merges after linked_id") and `part_of` ("issue_id
//!   is a sub-task of linked_id"). Nothing about it is specific to repositories.
//! - The order is read back through GraphQL (`mergeOrder`, `siblings`,
//!   `mergeAfter`, `mergeBefore`), `read_task` (`merge_order`, `siblings`) and
//!   the pull request description (a note before the run's summary).

use chrono::{Duration, Utc};
use hulahoop_core::{IssueEvent, IssueStatus};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::{IssueService, MilestoneService, RunService};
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

const WEB_PLAN: &str = "## Storefront\n\nAccept a plus sign in the login form's email field.\n";
const DOCS_PLAN: &str = "## Docs\n\nSay that a plus sign is accepted.\n";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    architect: Uuid,
    /// Project "Shop": `api`, `web` and `docs`.
    shop: Uuid,
    api: Uuid,
    web: Uuid,
    docs: Uuid,
    /// A milestone of Shop.
    milestone: Uuid,
    /// Project "Solo": one repository, `solo`.
    solo_project: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-task-splits-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let then = Utc::now() - Duration::minutes(10);
    let (shop, solo_project) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name, prefix) in [(shop, "Shop", "SHP"), (solo_project, "Solo", "SOL")] {
        sqlx::query(
            "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,?,?,?)",
        )
        .bind(id)
        .bind(workspace)
        .bind(name)
        .bind(prefix)
        .bind(then)
        .execute(&db.pool)
        .await
        .unwrap();
    }
    let (api, web, docs, solo) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    for (minute, id, project, name, description) in [
        (0, api, shop, "api", "The billing API."),
        (1, web, shop, "web", "The storefront."),
        (2, docs, shop, "docs", "The documentation."),
        (3, solo, solo_project, "solo", "The only one."),
    ] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, description, created_at, onboarded_at) values (?,?,?,?,'main','1',?,?, '2026-01-01T00:00:00Z')")
            .bind(id).bind(project).bind(name).bind(format!("/srv/{name}"))
            .bind(description).bind(then + Duration::minutes(minute))
            .execute(&db.pool).await.unwrap();
    }
    let (architect, developer) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [(architect, "Architect"), (developer, "Developer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        for repo in [api, web, docs, solo] {
            sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'',?)")
                .bind(id).bind(repo).bind(then)
                .execute(&db.pool).await.unwrap();
        }
    }
    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    let milestone = MilestoneService::new(&engine.db)
        .create(
            workspace,
            Some(shop),
            "Plus signs".into(),
            String::new(),
            None,
        )
        .await
        .unwrap()
        .id;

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
        web,
        docs,
        milestone,
        solo_project,
    }
}

impl Fixture {
    /// A task of Shop, filed as a person files it: no repository, in the
    /// milestone, high priority.
    async fn file(&self, title: &str, body: &str) -> Uuid {
        let task = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                milestone_id: Some(self.milestone),
                priority: Some("high".into()),
                title: title.into(),
                body: body.into(),
                ..NewIssue::default()
            })
            .await
            .unwrap()
            .id;
        // Step two already starts it without one; cleared again so a test
        // here fails for its own criterion.
        sqlx::query("update issues set repo_id = null where id = ?")
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        task
    }

    async fn key(&self, task: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .issue_key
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

    /// Moves the task to To do and returns the Architect's run that started.
    async fn plan(&self, task: Uuid) -> Uuid {
        self.engine.move_to(task, IssueStatus::Todo).await.unwrap();
        let Some(run) = self.live_run(task).await else {
            panic!("no run started in To do: {:?}", self.comments(task).await)
        };
        assert_eq!(
            RunService::new(&self.engine.db)
                .get(run)
                .await
                .unwrap()
                .agent_id,
            self.architect
        );
        run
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

    async fn person_token(&self) -> String {
        let owner = self.engine.db.local_user_id().await.unwrap();
        auth::create_api_token(&self.engine.db, owner, "mcp")
            .await
            .unwrap()
            .1
    }

    async fn rpc(&self, bearer: &str, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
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
        res.json().await.unwrap()
    }

    /// `tools/call`: `Ok(json of the text block)` or `Err(the refusal's text)`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Result<Value, String> {
        let body = self
            .rpc(
                bearer,
                "tools/call",
                json!({"name": tool, "arguments": arguments}),
            )
            .await;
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

    /// `choose_repository` with `others`, as a first turn calls it.
    async fn choose_with(
        &self,
        run: Uuid,
        repository: &str,
        others: Value,
    ) -> Result<Value, String> {
        let token = self.run_token(run).await;
        let mut arguments = json!({"repository": repository, "reason": "The work starts there."});
        if !others.is_null() {
            arguments["others"] = others;
        }
        self.call(&token, "choose_repository", arguments).await
    }

    async fn verdict(&self, run: Uuid, verdict: &str) {
        let token = self.run_token(run).await;
        self.ok(&token, "record_verdict", json!({"verdict": verdict}))
            .await;
    }

    async fn complete(&self, run: Uuid, completion: Value) -> reqwest::StatusCode {
        self.http
            .post(format!("{}/internal/runs/{run}/complete", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&completion)
            .send()
            .await
            .unwrap()
            .status()
    }

    fn planned() -> Value {
        json!({"status": "succeeded", "body": "Planned it.", "plan": "# Plan\n\nDo it.\n"})
    }

    async fn finish_planning(&self, run: Uuid) {
        assert_eq!(self.complete(run, Self::planned()).await, 200);
    }

    async fn finish_building(&self, run: Uuid) {
        let status = self
            .complete(
                run,
                json!({
                    "status": "succeeded",
                    "body": "Built it.",
                    "commit": "0123456789abcdef0123456789abcdef01234567",
                    "changed_paths": ["src/login.rs"],
                    "diff": "diff --git a/src/login.rs b/src/login.rs\n--- a/src/login.rs\n+++ b/src/login.rs\n@@ -1 +1 @@\n-old\n+new\n",
                }),
            )
            .await;
        assert_eq!(status, 200);
    }

    /// Plans `task` to its end: chooses `repository`, lists `others`, hands
    /// on, and a person accepts the split the turn proposed.
    async fn split(&self, task: Uuid, repository: &str, others: Value) -> Uuid {
        let run = self.plan(task).await;
        self.choose_with(run, repository, others.clone())
            .await
            .unwrap_or_else(|refusal| panic!("{others} was refused: {refusal}"));
        self.verdict(run, "done").await;
        self.finish_planning(run).await;
        self.accept(task).await;
        run
    }

    /// `accept_split` as a person calls it.
    async fn try_accept(&self, task: Uuid) -> Result<Value, String> {
        let person = self.person_token().await;
        let key = self.key(task).await;
        self.call(&person, "accept_split", json!({"task": key}))
            .await
    }

    async fn accept(&self, task: Uuid) -> Value {
        self.try_accept(task)
            .await
            .unwrap_or_else(|refusal| panic!("accept_split was refused: {refusal}"))
    }

    /// `propose_split` from the run's own token.
    async fn propose(&self, run: Uuid, sub_tasks: Value) -> Result<Value, String> {
        let token = self.run_token(run).await;
        self.call(
            &token,
            "propose_split",
            json!({"sub_tasks": sub_tasks, "reason": "The parts ship apart."}),
        )
        .await
    }

    /// A planning turn on `task` that proposes `sub_tasks` and hands on with a
    /// plan.
    async fn propose_and_plan(&self, task: Uuid, sub_tasks: Value) -> Uuid {
        let run = self.plan(task).await;
        self.propose(run, sub_tasks.clone())
            .await
            .unwrap_or_else(|refusal| panic!("{sub_tasks} was refused: {refusal}"));
        self.verdict(run, "done").await;
        self.finish_planning(run).await;
        run
    }

    /// The parent's sub-tasks in their order.
    async fn sub_tasks(&self, parent: Uuid) -> Vec<Uuid> {
        sqlx::query_scalar(
            "select issue_id from issue_links where linked_id = ? and kind = 'part_of' order by position",
        )
        .bind(parent)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// `(state, dismiss_reason)` of each split proposal of the task, oldest
    /// first.
    async fn proposals(&self, task: Uuid) -> Vec<(String, Option<String>)> {
        sqlx::query_as(
            "select state, dismiss_reason from split_proposals where issue_id = ? order by created_at",
        )
        .bind(task)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// The body of the task's pinned comment, with its author type.
    async fn pinned(&self, task: Uuid) -> Option<(String, String)> {
        let issue = IssueService::new(&self.engine.db).get(task).await.unwrap();
        let id = issue.pinned_comment_id?;
        sqlx::query_as("select body, author_type from comments where id = ?")
            .bind(id)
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

    /// The run's input (`input.json`), as the runner hands it to the agent.
    async fn input(&self, run: Uuid) -> Value {
        let spec = self.spec(run).await;
        let path = spec["input_path"].as_str().expect("an input path");
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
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

    /// Every task of Shop other than `task`, oldest first.
    async fn others_than(&self, task: Uuid) -> Vec<Uuid> {
        sqlx::query_scalar(
            "select id from issues where project_id = ? and id <> ? order by created_at, number",
        )
        .bind(self.shop)
        .bind(task)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// The one task split off `task` into `repo`.
    async fn follow_up(&self, task: Uuid, repo: Uuid) -> Uuid {
        let found: Vec<Uuid> = sqlx::query_scalar(
            "select id from issues where project_id = ?1 and id <> ?2 and repo_id = ?3
                and id in (select issue_id from issue_links where linked_id = ?2 and kind = 'part_of')",
        )
        .bind(self.shop)
        .bind(task)
        .bind(repo)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap();
        assert_eq!(found.len(), 1, "one follow-up task in that repository");
        found[0]
    }

    /// The chosen repository's sub-task of a split `task`, started by a
    /// person and planned, so its Developer's turn is live.
    async fn build_own_share(&self, task: Uuid) -> Uuid {
        let own = self.follow_up(task, self.api).await;
        self.engine.start_run(own, None, None).await.unwrap();
        let planning = self.live_run(own).await.expect("the Architect's turn");
        self.verdict(planning, "done").await;
        self.finish_planning(planning).await;
        own
    }

    async fn comments(&self, task: Uuid) -> Vec<String> {
        sqlx::query_scalar("select body from comments where issue_id = ? order by created_at")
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

    /// The task's order fields through GraphQL.
    async fn order(&self, task: Uuid) -> Value {
        let data = self
            .gql(format!(
                r#"{{ issue(id: "{task}") {{ key mergeOrder mergeAfter mergeBefore
                     siblings {{ id key title status repoName mergeOrder prNumber prUrl settled }} }} }}"#
            ))
            .await
            .unwrap();
        data["issue"].clone()
    }

    /// Marks a task merged, as a landed pull request does.
    async fn merged(&self, task: Uuid) {
        sqlx::query("update issues set merged_at = ?, status = 'done' where id = ?")
            .bind(Utc::now())
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn set_status(&self, task: Uuid, status: &str) {
        sqlx::query("update issues set status = ? where id = ?")
            .bind(status)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn set_pr(&self, task: Uuid, number: i64, url: &str) {
        sqlx::query("update issues set pr_number = ?, pr_url = ? where id = ?")
            .bind(number)
            .bind(url)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// Builds the task's live Developer run to In review, then claims jobs
    /// until its `open_pr` comes up, and returns that job's spec.
    async fn open_pr_spec(&self, task: Uuid) -> Value {
        let building = self
            .live_run(task)
            .await
            .expect("the Developer's turn started");
        self.verdict(building, "done").await;
        self.finish_building(building).await;
        for _ in 0..20 {
            let res = self
                .http
                .post(format!("{}/internal/jobs/claim", self.base))
                .bearer_auth(SERVER_TOKEN)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
            let envelope: Value = res.json().await.unwrap();
            if envelope.is_null() {
                break;
            }
            if envelope["job"]["kind"] == "open_pr"
                && envelope["job"]["issue_id"] == json!(task.to_string())
            {
                return envelope["spec"].clone();
            }
        }
        panic!("no open_pr job was queued for the task")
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
}

fn web_before() -> Value {
    json!([{"repository": "web", "plan": WEB_PLAN, "merge": "before"}])
}

fn keys(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

// --- The tool ---------------------------------------------------------------------

/// `tools/list` shows `others` on `choose_repository` as an array of objects
/// with `repository`, `plan` and `merge` required and `title` optional.
#[tokio::test]
async fn choose_repository_lists_others_as_an_array_of_objects() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    let run = f.plan(task).await;
    let token = f.run_token(run).await;
    let body = f.rpc(&token, "tools/list", json!({})).await;
    let tool = body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "choose_repository")
        .unwrap_or_else(|| panic!("choose_repository is offered: {body}"))
        .clone();
    let schema = &tool["inputSchema"];
    assert!(
        !keys(&schema["required"]).contains(&"others".to_string()),
        "others is optional: {schema}"
    );
    let others = &schema["properties"]["others"];
    assert_eq!(others["type"], "array", "{schema}");
    assert!(
        others["description"]
            .as_str()
            .is_some_and(|text| text.contains("at most 7")),
        "the sub-task cap less this task's own: {others}"
    );
    let items = &others["items"];
    assert_eq!(items["type"], "object", "{others}");
    assert_eq!(items["additionalProperties"], false, "{others}");
    let mut required = keys(&items["required"]);
    required.sort();
    assert_eq!(required, vec!["merge", "plan", "repository"]);
    for field in ["repository", "plan", "merge", "title"] {
        assert!(items["properties"][field].is_object(), "{field}: {items}");
    }
    assert_eq!(
        items["properties"]["merge"]["enum"],
        json!(["before", "after"])
    );
}

/// The call only records: no task exists until the turn ends. The answer
/// names the others and still says when it takes effect.
#[tokio::test]
async fn a_call_alone_creates_nothing() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    let run = f.plan(task).await;
    let answer = f.choose_with(run, "api", web_before()).await.unwrap();
    assert_eq!(
        answer["others"],
        json!([{"repository": "web", "merge": "before"}]),
        "{answer}"
    );
    assert!(answer["takes_effect"].is_string(), "{answer}");
    assert!(
        f.others_than(task).await.is_empty(),
        "nothing is created by the call"
    );
}

/// A later call without `others` replaces the record: the turn then splits
/// nothing off.
#[tokio::test]
async fn a_later_call_without_others_clears_the_split() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    let run = f.plan(task).await;
    f.choose_with(run, "api", web_before()).await.unwrap();
    f.choose_with(run, "api", Value::Null).await.unwrap();
    f.verdict(run, "done").await;
    f.finish_planning(run).await;
    assert_eq!(
        IssueService::new(&f.engine.db)
            .get(task)
            .await
            .unwrap()
            .repo_id,
        Some(f.api)
    );
    assert!(f.others_than(task).await.is_empty());
    assert!(f.order(task).await["siblings"]
        .as_array()
        .unwrap()
        .is_empty());
}

/// Each refusal returns an error and stores nothing: neither the repository
/// nor the split, so the turn that ends after it blocks the task without a
/// repository and creates no task.
#[tokio::test]
async fn each_refusal_stores_nothing() {
    let f = fixture().await;
    let eight: Vec<Value> = (0..8)
        .map(|i| json!({"repository": if i % 2 == 0 { "web" } else { "docs" }, "plan": format!("Part {i}"), "merge": "after"}))
        .collect();
    let cases: Vec<(&str, Value)> = vec![
        ("more than 7 entries", Value::Array(eight)),
        (
            "a repository outside the project",
            json!([{"repository": "solo", "plan": WEB_PLAN, "merge": "after"}]),
        ),
        (
            "an unknown repository",
            json!([{"repository": "mobile", "plan": WEB_PLAN, "merge": "after"}]),
        ),
        (
            "this task's own choice",
            json!([{"repository": "API", "plan": WEB_PLAN, "merge": "after"}]),
        ),
        (
            "the same repository twice",
            json!([
                {"repository": "web", "plan": WEB_PLAN, "merge": "after"},
                {"repository": "Web", "plan": DOCS_PLAN, "merge": "before"}
            ]),
        ),
        (
            "an empty plan",
            json!([{"repository": "web", "plan": "  \n", "merge": "after"}]),
        ),
        (
            "an oversized plan",
            json!([{"repository": "web", "plan": "x".repeat(65537), "merge": "after"}]),
        ),
        (
            "a title over 200 characters",
            json!([{"repository": "web", "plan": WEB_PLAN, "merge": "after", "title": "t".repeat(201)}]),
        ),
        (
            "an unknown merge value",
            json!([{"repository": "web", "plan": WEB_PLAN, "merge": "first"}]),
        ),
        (
            "a missing plan",
            json!([{"repository": "web", "merge": "after"}]),
        ),
        (
            "an unknown key in an entry",
            json!([{"repository": "web", "plan": WEB_PLAN, "merge": "after", "order": 1}]),
        ),
        (
            "not a list",
            json!({"repository": "web", "plan": WEB_PLAN, "merge": "after"}),
        ),
    ];
    for (case, others) in cases {
        let task = f.file(&format!("Refused: {case}"), "").await;
        let run = f.plan(task).await;
        let refusal = f
            .choose_with(run, "api", others)
            .await
            .expect_err(&format!("{case} must be refused"));
        assert!(!refusal.trim().is_empty(), "{case}: the refusal says why");
        if case == "more than 7 entries" {
            assert!(refusal.contains('7'), "{case}: names the limit: {refusal}");
        }
        f.verdict(run, "done").await;
        f.finish_planning(run).await;
        let issue = IssueService::new(&f.engine.db).get(task).await.unwrap();
        assert_eq!(
            issue.repo_id, None,
            "{case}: the refused call recorded a repository"
        );
        assert_eq!(issue.status, "blocked", "{case}");
    }
    let created: i64 = sqlx::query_scalar(
        "select count(*) from issues where project_id = ? and repo_id is not null",
    )
    .bind(f.shop)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(
        created, 0,
        "no follow-up task was created by a refused call"
    );
}

/// A task already part of a split cannot split again (D8), even when its
/// repository is given back and chosen anew; choosing alone still works.
#[tokio::test]
async fn a_task_in_a_split_cannot_split_again() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(
        task,
        "api",
        json!([{"repository": "web", "plan": WEB_PLAN, "merge": "after"}]),
    )
    .await;
    // A sub-task whose repository is open again chooses, but cannot split.
    let web = f.follow_up(task, f.web).await;
    sqlx::query("update issues set repo_id = null where id = ?")
        .bind(web)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    f.engine.start_run(web, None, None).await.unwrap();
    let run = f.live_run(web).await.expect("the Architect's turn");
    let refusal = f
        .choose_with(
            run,
            "web",
            json!([{"repository": "docs", "plan": DOCS_PLAN, "merge": "after"}]),
        )
        .await
        .expect_err("a second split must be refused");
    assert!(refusal.contains("already part of a split"), "{refusal}");
    f.choose_with(run, "web", Value::Null).await.unwrap();
    assert_eq!(
        f.others_than(task).await.len(),
        2,
        "still the two sub-tasks"
    );
}

// --- Done when ----------------------------------------------------------------

/// Done when: a task that needs changes in two repositories ends its planning
/// turn, once a person accepts, as a parent of one linked sub-task per
/// repository.
#[tokio::test]
async fn a_two_repository_task_ends_planning_as_a_parent_of_one_sub_task_per_repository() {
    let f = fixture().await;
    let task = f
        .file("Accept plus signs", "Emails with a plus sign are refused.")
        .await;
    f.split(task, "api", web_before()).await;

    let origin = IssueService::new(&f.engine.db).get(task).await.unwrap();
    assert_eq!(origin.repo_id, None, "the parent works in no repository");
    assert_eq!(
        origin.status, "todo",
        "a parent follows its sub-tasks: queued, none claimed yet"
    );

    let created = f.others_than(task).await;
    assert_eq!(created.len(), 2, "one sub-task per repository");
    let own = IssueService::new(&f.engine.db)
        .get(f.follow_up(task, f.api).await)
        .await
        .unwrap();
    assert_eq!(own.status, "todo", "the chosen repository's share goes on");
    let follow = IssueService::new(&f.engine.db)
        .get(f.follow_up(task, f.web).await)
        .await
        .unwrap();
    assert_eq!(
        follow.repo_id,
        Some(f.web),
        "already assigned to its repository"
    );
    assert_eq!(follow.project_id, Some(f.shop));
    assert_eq!(follow.milestone_id, Some(f.milestone));
    assert_eq!(follow.priority, origin.priority);
    assert_eq!(follow.status, "todo");
    assert_eq!(follow.body, WEB_PLAN, "its part of the plan, unchanged");
    assert_eq!(follow.title, "Accept plus signs (web)", "the default title");
    assert_eq!(own.assignee_id, None, "a held sub-task has nobody assigned");

    // web merges first, so it starts; api waits on it.
    assert!(
        f.live_run(follow.id).await.is_some(),
        "the first one starts"
    );
    assert_eq!(f.run_count(own.id).await, 0, "held until web merges");

    // They point at each other.
    let mine = f.order(own.id).await;
    let theirs = f.order(follow.id).await;
    assert_eq!(
        mine["siblings"][0]["key"],
        follow.issue_key.as_str(),
        "{mine}"
    );
    assert_eq!(mine["siblings"][0]["repoName"], "web", "{mine}");
    assert_eq!(
        theirs["siblings"][0]["key"],
        own.issue_key.as_str(),
        "{theirs}"
    );
    assert_eq!(theirs["siblings"][0]["repoName"], "api", "{theirs}");
}

/// A title given in the entry is the new task's title.
#[tokio::test]
async fn an_entry_title_names_the_new_task() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(
        task,
        "api",
        json!([{"repository": "web", "plan": WEB_PLAN, "merge": "after", "title": "Storefront: accept plus signs"}]),
    )
    .await;
    let follow = f.follow_up(task, f.web).await;
    assert_eq!(
        IssueService::new(&f.engine.db)
            .get(follow)
            .await
            .unwrap()
            .title,
        "Storefront: accept plus signs"
    );
}

/// Done when: both tasks show which merges first, through GraphQL (the card
/// and the panel) and through `read_task` for both token kinds.
#[tokio::test]
async fn both_tasks_show_which_merges_first() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(task, "api", web_before()).await;
    let follow = f.follow_up(task, f.web).await;
    let own = f.follow_up(task, f.api).await;
    let (origin_key, follow_key) = (f.key(own).await, f.key(follow).await);

    let first = f.order(follow).await;
    assert_eq!(first["mergeOrder"], 1, "{first}");
    assert_eq!(keys(&first["mergeAfter"]), Vec::<String>::new(), "{first}");
    assert_eq!(
        keys(&first["mergeBefore"]),
        vec![origin_key.clone()],
        "{first}"
    );

    let second = f.order(own).await;
    assert_eq!(second["mergeOrder"], 2, "{second}");
    assert_eq!(
        keys(&second["mergeAfter"]),
        vec![follow_key.clone()],
        "{second}"
    );
    assert_eq!(
        keys(&second["mergeBefore"]),
        Vec::<String>::new(),
        "{second}"
    );
    let sibling = &second["siblings"][0];
    assert_eq!(sibling["mergeOrder"], 1, "{second}");
    assert_eq!(sibling["status"], "todo", "{second}");
    assert_eq!(sibling["settled"], false, "{second}");
    assert!(
        sibling["prNumber"].is_null() && sibling["prUrl"].is_null(),
        "{second}"
    );

    // read_task, as the run working the task reads it.
    f.engine.start_run(own, None, None).await.unwrap();
    let building = f.live_run(own).await.expect("the Architect's turn");
    let token = f.run_token(building).await;
    let read = f.ok(&token, "read_task", json!({})).await;
    assert_eq!(read["merge_order"], 2, "{read}");
    let siblings = read["siblings"]
        .as_array()
        .unwrap_or_else(|| panic!("{read}"));
    assert_eq!(siblings.len(), 1, "{read}");
    assert_eq!(siblings[0]["key"], follow_key.as_str());
    assert_eq!(siblings[0]["title"], "Accept plus signs (web)");
    assert_eq!(siblings[0]["status"], "todo");
    assert_eq!(siblings[0]["repository"], "web");
    assert_eq!(siblings[0]["merge_order"], 1);
    assert!(siblings[0]["pull_request"].is_null(), "{read}");
    assert_eq!(siblings[0]["settled"], false);

    // read_task, as a person reads the follow-up.
    let person = f.person_token().await;
    let read = f
        .ok(&person, "read_task", json!({"task": follow_key}))
        .await;
    assert_eq!(read["merge_order"], 1, "{read}");
    assert_eq!(read["siblings"][0]["key"], origin_key.as_str(), "{read}");
    assert_eq!(read["siblings"][0]["repository"], "api", "{read}");
    assert_eq!(read["siblings"][0]["merge_order"], 2, "{read}");
}

/// `merge: after` puts this task first.
#[tokio::test]
async fn after_puts_this_task_first() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(
        task,
        "api",
        json!([{"repository": "web", "plan": WEB_PLAN, "merge": "after"}]),
    )
    .await;
    let follow = f.follow_up(task, f.web).await;
    let task = f.follow_up(task, f.api).await;
    assert_eq!(f.order(task).await["mergeOrder"], 1);
    assert_eq!(f.order(follow).await["mergeOrder"], 2);
    assert_eq!(
        keys(&f.order(task).await["mergeBefore"]),
        vec![f.key(follow).await]
    );
    assert_eq!(
        keys(&f.order(follow).await["mergeAfter"]),
        vec![f.key(task).await]
    );
}

/// Mixed entries (D3): `before` entries in the order given, this task, then
/// the `after` entries in the order given.
#[tokio::test]
async fn mixed_entries_follow_the_order_given() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(
        task,
        "api",
        json!([
            {"repository": "web", "plan": WEB_PLAN, "merge": "after"},
            {"repository": "docs", "plan": DOCS_PLAN, "merge": "before"}
        ]),
    )
    .await;
    let (web, docs) = (
        f.follow_up(task, f.web).await,
        f.follow_up(task, f.docs).await,
    );
    let task = f.follow_up(task, f.api).await;
    assert_eq!(f.order(docs).await["mergeOrder"], 1);
    assert_eq!(f.order(task).await["mergeOrder"], 2);
    assert_eq!(f.order(web).await["mergeOrder"], 3);
    let siblings = f.order(task).await["siblings"].clone();
    let order: Vec<String> = siblings
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        order,
        vec![f.key(docs).await, f.key(web).await],
        "siblings in merge order"
    );
    // The last one waits for both before it.
    let mut after = keys(&f.order(web).await["mergeAfter"]);
    after.sort();
    let mut expected = vec![f.key(docs).await, f.key(task).await];
    expected.sort();
    assert_eq!(after, expected);
    // Every follow-up sees all the others, not only the origin.
    assert_eq!(f.order(web).await["siblings"].as_array().unwrap().len(), 2);
}

/// Once the task that merges first is merged, or cancelled, the next no
/// longer waits on it, and its sibling entry says it is settled.
#[tokio::test]
async fn a_merged_or_cancelled_sibling_no_longer_holds_the_next_back() {
    let f = fixture().await;
    let merged = f.file("Merged first", "").await;
    f.split(merged, "api", web_before()).await;
    let first = f.follow_up(merged, f.web).await;
    f.merged(first).await;
    let order = f.order(merged).await;
    assert_eq!(keys(&order["mergeAfter"]), Vec::<String>::new(), "{order}");
    assert_eq!(order["siblings"][0]["settled"], true, "{order}");

    let cancelled = f.file("Cancelled first", "").await;
    f.split(
        cancelled,
        "api",
        json!([{"repository": "docs", "plan": DOCS_PLAN, "merge": "before"}]),
    )
    .await;
    let first = f.follow_up(cancelled, f.docs).await;
    f.set_status(first, "cancelled").await;
    let order = f.order(cancelled).await;
    assert_eq!(keys(&order["mergeAfter"]), Vec::<String>::new(), "{order}");
    assert_eq!(order["siblings"][0]["settled"], true, "{order}");
}

/// A task that was never split shows no order and no siblings.
#[tokio::test]
async fn a_task_never_split_shows_no_order() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    let run = f.plan(task).await;
    f.choose_with(run, "api", Value::Null).await.unwrap();
    f.verdict(run, "done").await;
    f.finish_planning(run).await;
    let order = f.order(task).await;
    assert!(order["mergeOrder"].is_null(), "{order}");
    assert_eq!(order["mergeAfter"], json!([]));
    assert_eq!(order["mergeBefore"], json!([]));
    assert_eq!(order["siblings"], json!([]));
    let person = f.person_token().await;
    let read = f
        .ok(&person, "read_task", json!({"task": f.key(task).await}))
        .await;
    assert!(read["merge_order"].is_null(), "{read}");
    assert_eq!(read["siblings"], json!([]), "{read}");
}

// --- Idempotent, and only on a handover -----------------------------------------

/// Completing the same run twice files one proposal, and accepting it twice
/// creates each sub-task once.
#[tokio::test]
async fn completing_the_same_run_twice_files_one_proposal() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    let run = f.plan(task).await;
    f.choose_with(run, "api", web_before()).await.unwrap();
    f.verdict(run, "done").await;
    f.finish_planning(run).await;
    let _ = f.complete(run, Fixture::planned()).await;
    assert_eq!(f.proposals(task).await, vec![("open".to_string(), None)]);
    f.accept(task).await;
    let again = f.try_accept(task).await;
    assert!(again.is_err(), "a second accept is refused: {again:?}");
    assert_eq!(f.others_than(task).await.len(), 2);
}

/// A failed or cancelled turn creates nothing, even when it recorded a split.
#[tokio::test]
async fn a_failed_or_cancelled_turn_creates_nothing() {
    let f = fixture().await;
    let failed = f.file("Failed", "").await;
    let run = f.plan(failed).await;
    f.choose_with(run, "api", web_before()).await.unwrap();
    f.verdict(run, "done").await;
    f.complete(
        run,
        json!({"status": "failed", "error": "the model went away", "body": ""}),
    )
    .await;
    assert!(
        f.others_than(failed).await.is_empty(),
        "a failed turn split something off"
    );

    let cancelled = f.file("Cancelled", "").await;
    let run = f.plan(cancelled).await;
    f.choose_with(run, "api", web_before()).await.unwrap();
    f.verdict(run, "done").await;
    f.engine.cancel_run(run).await.unwrap();
    f.finish_planning(run).await;
    let found: i64 = sqlx::query_scalar("select count(*) from issues where project_id = ? and (title like 'Failed (%' or title like 'Cancelled (%')")
        .bind(f.shop)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(found, 0, "a cancelled turn split something off");
}

/// A turn that asks a question instead of handing on creates nothing.
#[tokio::test]
async fn a_question_creates_nothing() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    let run = f.plan(task).await;
    f.choose_with(run, "api", web_before()).await.unwrap();
    let token = f.run_token(run).await;
    f.ok(&token, "ask_question", json!({"question": "Which form?"}))
        .await;
    f.finish_planning(run).await;
    assert!(f.others_than(task).await.is_empty());
}

// --- What each task is told ---------------------------------------------------------

/// The parent has one Server comment naming its sub-tasks, where they stand
/// and the merge order; each sub-task's names the parent and the order.
#[tokio::test]
async fn each_task_is_told_about_the_split() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(task, "api", web_before()).await;
    let follow = f.follow_up(task, f.web).await;
    let own = f.follow_up(task, f.api).await;
    let (parent_key, follow_key, own_key) =
        (f.key(task).await, f.key(follow).await, f.key(own).await);
    let order = format!("Merge order: {follow_key}, then {own_key}.");

    let on_parent: Vec<String> = f
        .server_comments(task)
        .await
        .into_iter()
        .filter(|c| c.contains(&follow_key))
        .collect();
    assert_eq!(on_parent.len(), 1, "{:?}", f.comments(task).await);
    assert!(
        on_parent[0].contains("accepted the split"),
        "{}",
        on_parent[0]
    );
    assert!(on_parent[0].contains(&own_key), "{}", on_parent[0]);
    assert!(on_parent[0].contains(&order), "{}", on_parent[0]);

    for sub in [follow, own] {
        let told: Vec<String> = f
            .server_comments(sub)
            .await
            .into_iter()
            .filter(|c| c.contains(&parent_key))
            .collect();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(
            told[0].starts_with(&format!("Part of {parent_key}.")),
            "{told:?}"
        );
        assert!(told[0].contains(&order), "{told:?}");
    }
}

// --- The pull request ---------------------------------------------------------------

/// The later task's pull request description starts with the merge order,
/// then a rule, then the run's summary (not the task's description); the
/// sibling's line shows its pull request URL.
#[tokio::test]
async fn the_later_pull_request_names_what_merges_first() {
    let f = fixture().await;
    let description = "Emails with a plus sign are refused.";
    let task = f.file("Accept plus signs", description).await;
    f.split(task, "api", web_before()).await;
    let follow = f.follow_up(task, f.web).await;
    let follow_key = f.key(follow).await;
    let url = "https://github.com/acme/web/pull/7";
    f.set_pr(follow, 7, url).await;

    let own = f.build_own_share(task).await;
    let spec = f.open_pr_spec(own).await;
    let body = spec["pull_request"]["body"]
        .as_str()
        .unwrap_or_else(|| panic!("no body: {spec}"));
    assert!(body.starts_with("**Merge order.**"), "{body}");
    let (note, rest) = body
        .split_once("\n---\n\n")
        .unwrap_or_else(|| panic!("a rule follows the note: {body}"));
    assert!(note.starts_with("**Merge order.**"), "{note}");
    assert!(
        rest.starts_with("Built it."),
        "the run's summary follows the rule: {body}"
    );
    assert!(!body.contains(description), "no copy of the task: {body}");
    let first = body
        .lines()
        .position(|line| line.starts_with("1. ") && line.contains(&follow_key))
        .unwrap_or_else(|| panic!("the sibling is first: {body}"));
    let line = body.lines().nth(first).unwrap();
    assert!(line.contains("`web`") && line.contains(url), "{line}");
    let this = body
        .lines()
        .position(|line| line.starts_with("2. ") && line.contains("**This pull request**"))
        .unwrap_or_else(|| panic!("this pull request is second: {body}"));
    assert!(body.lines().nth(this).unwrap().contains("`api`"), "{body}");
}

/// A sibling with no pull request says so; a merged or cancelled one says so.
#[tokio::test]
async fn the_note_says_how_each_sibling_stands() {
    let f = fixture().await;
    let cases = [
        ("none", "no pull request yet"),
        ("merged", "· merged"),
        ("cancelled", "· cancelled"),
    ];
    for (state, expected) in cases {
        let task = f.file(&format!("State {state}"), "Do it.").await;
        f.split(task, "api", web_before()).await;
        let follow = f.follow_up(task, f.web).await;
        match state {
            "merged" => {
                f.set_pr(follow, 9, "https://github.com/acme/web/pull/9")
                    .await;
                f.merged(follow).await;
            }
            "cancelled" => f.set_status(follow, "cancelled").await,
            _ => {}
        }
        let own = f.build_own_share(task).await;
        let spec = f.open_pr_spec(own).await;
        let body = spec["pull_request"]["body"].as_str().unwrap().to_string();
        let key = f.key(follow).await;
        let line = body
            .lines()
            .find(|line| line.contains(&key))
            .unwrap_or_else(|| panic!("{state}: no line for the sibling: {body}"));
        assert!(line.trim_end().ends_with(expected), "{state}: {line}");
        // The next case looks its follow-up up by repository in Shop.
        sqlx::query("update issues set project_id = ? where id = ?")
            .bind(f.solo_project)
            .bind(follow)
            .execute(&f.engine.db.pool)
            .await
            .unwrap();
    }
}

/// A task that is not split opens its pull request with the run's summary
/// alone: no merge-order note, no rule, no copy of the task's description.
#[tokio::test]
async fn an_unsplit_pull_requests_description_is_the_runs_summary() {
    let f = fixture().await;
    let description = "Emails with a plus sign are refused.\n\n- keep `+`\n";
    let task = f.file("Accept plus signs", description).await;
    let run = f.plan(task).await;
    f.choose_with(run, "api", Value::Null).await.unwrap();
    f.verdict(run, "done").await;
    f.finish_planning(run).await;
    let spec = f.open_pr_spec(task).await;
    let body = spec["pull_request"]["body"]
        .as_str()
        .unwrap_or_else(|| panic!("no body: {spec}"));
    assert_eq!(body.trim_end(), "Built it.", "{spec}");
    assert!(!body.contains("Merge order"), "{body}");
    assert!(!body.contains("\n---\n"), "{body}");
    assert!(!body.contains(description), "{body}");
}

// --- The links are general ------------------------------------------------------------

/// The split is stored as general links between two tasks: each follow-up
/// is `part_of` the origin, and each task merges `after` the one before it
/// in the order.
#[tokio::test]
async fn the_split_is_stored_as_general_links() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(
        task,
        "api",
        json!([
            {"repository": "web", "plan": WEB_PLAN, "merge": "after"},
            {"repository": "docs", "plan": DOCS_PLAN, "merge": "before"}
        ]),
    )
    .await;
    let (web, docs) = (
        f.follow_up(task, f.web).await,
        f.follow_up(task, f.docs).await,
    );
    let own = f.follow_up(task, f.api).await;
    // Order: docs, api (the chosen repository), web; all three part of the
    // task, which has no link of its own.
    assert_eq!(
        f.links_from(docs).await,
        vec![("part_of".to_string(), task)]
    );
    assert_eq!(
        f.links_from(own).await,
        vec![("after".to_string(), docs), ("part_of".to_string(), task)]
    );
    assert_eq!(
        f.links_from(web).await,
        vec![("after".to_string(), own), ("part_of".to_string(), task)]
    );
    assert!(f.links_from(task).await.is_empty());
}

/// An `after` link between two tasks of the same repository, made without any
/// split, is read the same way: the link knows nothing about repositories.
#[tokio::test]
async fn an_after_link_inside_one_repository_shows_the_order() {
    let f = fixture().await;
    let (first, second) = (f.file("First", "").await, f.file("Second", "").await);
    for task in [first, second] {
        sqlx::query("update issues set repo_id = ? where id = ?")
            .bind(f.api)
            .bind(task)
            .execute(&f.engine.db.pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "insert into issue_links (issue_id, linked_id, kind, created_at) values (?, ?, 'after', ?)",
    )
    .bind(second)
    .bind(first)
    .bind(Utc::now())
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(
        keys(&f.order(second).await["mergeAfter"]),
        vec![f.key(first).await]
    );
    assert_eq!(
        keys(&f.order(first).await["mergeBefore"]),
        vec![f.key(second).await]
    );
    f.merged(first).await;
    assert_eq!(f.order(second).await["mergeAfter"], json!([]));
}

// --- Leaving the split ------------------------------------------------------------------

/// Moving a split task to another project takes it out of the split: it and
/// its former siblings no longer name each other.
#[tokio::test]
async fn moving_a_split_task_to_another_project_takes_it_out() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    f.split(task, "api", web_before()).await;
    // The api sub-task is held behind web, so it has no run to stop the move.
    let held = f.follow_up(task, f.api).await;
    f.gql(format!(
        r#"mutation {{ updateIssue(id: "{held}", projectId: "{}") {{ id }} }}"#,
        f.solo_project
    ))
    .await
    .unwrap();
    let moved = f.order(held).await;
    assert!(moved["mergeOrder"].is_null(), "{moved}");
    assert_eq!(moved["siblings"], json!([]), "{moved}");
    assert_eq!(moved["mergeAfter"], json!([]), "{moved}");
    let origin = f.order(task).await;
    assert_eq!(origin["siblings"], json!([]), "{origin}");
    assert_eq!(origin["mergeAfter"], json!([]), "{origin}");
    assert!(f.links_from(held).await.is_empty());
    assert!(f.links_from(task).await.is_empty());
}

// --- A split proposed by the planning turn --------------------------------------------

const COLUMN_PLAN: &str = "## Column\n\nAdd the column.\n";
const BACKFILL_PLAN: &str = "## Backfill\n\nFill the column.\n";

/// Two sub-tasks in `api`, then one in `docs`.
fn three_parts() -> Value {
    json!([
        {"title": "Add the column", "plan": COLUMN_PLAN, "repository": "api"},
        {"title": "Fill the column", "plan": BACKFILL_PLAN, "repository": "api"},
        {"title": "Document the column", "plan": DOCS_PLAN, "repository": "docs"}
    ])
}

/// Where `needle` starts in `text`, or a panic naming both.
fn at(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("{needle:?} is missing from: {text}"))
}

/// Done when 1 and 2: a planning turn proposes a split, nothing exists until a
/// person accepts, and the accepted sub-tasks sit under the parent in the
/// proposed order with its project, priority and milestone and each its part
/// of the plan. The parent waits with no run; sub-tasks run by their rules.
#[tokio::test]
async fn a_planning_turn_proposes_sub_tasks_and_a_person_accepts_them() {
    let f = fixture().await;
    let task = f.file("Store the plus sign", "Keep `+`.").await;
    let run = f.plan(task).await;
    let answer = f.propose(run, three_parts()).await.unwrap();
    assert_eq!(answer["recorded"], "split", "{answer}");
    assert_eq!(answer["sub_tasks"], 3, "{answer}");
    assert!(answer["takes_effect"].is_string(), "{answer}");
    assert!(
        f.others_than(task).await.is_empty(),
        "the call creates nothing"
    );
    f.verdict(run, "done").await;
    f.finish_planning(run).await;

    let waiting = IssueService::new(&f.engine.db).get(task).await.unwrap();
    assert_eq!(waiting.status, "blocked", "a person decides");
    let (question, author) = f.pinned(task).await.expect("the proposal is pinned");
    assert_eq!(author, "agent", "the planner asks");
    assert!(question.contains("sub-task"), "{question}");
    assert!(
        question.ends_with("You can accept this split, reject it, or say what should change."),
        "{question}"
    );
    let positions = [
        at(&question, "Add the column"),
        at(&question, "Fill the column"),
        at(&question, "Document the column"),
    ];
    assert!(positions.windows(2).all(|w| w[0] < w[1]), "{question}");
    assert!(
        f.others_than(task).await.is_empty(),
        "nothing before accept"
    );
    assert_eq!(f.proposals(task).await, vec![("open".to_string(), None)]);

    let person = f.person_token().await;
    let read = f
        .ok(&person, "read_split", json!({"task": f.key(task).await}))
        .await;
    assert_eq!(read["state"], "open", "{read}");
    assert_eq!(
        read["sub_tasks"].as_array().map(Vec::len),
        Some(3),
        "{read}"
    );
    assert_eq!(read["sub_tasks"][1]["title"], "Fill the column", "{read}");

    let accepted = f.accept(task).await;
    let parent = IssueService::new(&f.engine.db).get(task).await.unwrap();
    assert_eq!(
        parent.status, "todo",
        "a parent follows its sub-tasks, none of which has a claimed run: {accepted}"
    );
    assert_eq!(parent.pinned_comment_id, None, "the question is settled");
    assert_eq!(parent.repo_id, None);
    assert!(f.live_run(task).await.is_none(), "a parent gets no run");
    assert_eq!(
        f.proposals(task).await,
        vec![("accepted".to_string(), None)]
    );

    let subs = f.sub_tasks(task).await;
    assert_eq!(subs.len(), 3, "{accepted}");
    let expected = [
        ("Add the column", COLUMN_PLAN, f.api),
        ("Fill the column", BACKFILL_PLAN, f.api),
        ("Document the column", DOCS_PLAN, f.docs),
    ];
    for (i, (sub, (title, plan, repo))) in subs.iter().zip(expected).enumerate() {
        let issue = IssueService::new(&f.engine.db).get(*sub).await.unwrap();
        assert_eq!(issue.title, title, "position {i}");
        assert_eq!(issue.body, plan, "{title}: its part of the plan");
        assert_eq!(issue.repo_id, Some(repo), "{title}");
        assert_eq!(issue.project_id, Some(f.shop), "{title}");
        assert_eq!(issue.milestone_id, Some(f.milestone), "{title}");
        assert_eq!(issue.priority, parent.priority, "{title}");
        assert_eq!(issue.status, "todo", "{title}");
        assert_eq!(
            accepted["sub_tasks"][i]["key"],
            issue.issue_key.as_str(),
            "{accepted}"
        );
    }
    assert!(f.live_run(subs[0]).await.is_some(), "the first one starts");
    assert_eq!(f.run_count(subs[1]).await, 0, "same repository: it waits");
    assert!(
        f.live_run(subs[2]).await.is_some(),
        "another repository runs alongside"
    );
    assert!(
        f.server_comments(task)
            .await
            .iter()
            .any(|c| c.contains("accepted the split")),
        "{:?}",
        f.comments(task).await
    );
}

/// Done when 3: a person rejects the split. Nothing is created, the proposal
/// keeps the reason, and the planner's next turn is given it.
#[tokio::test]
async fn rejecting_the_split_lets_the_next_planning_turn_read_why() {
    let f = fixture().await;
    let task = f.file("Store the plus sign", "").await;
    let first = f.propose_and_plan(task, three_parts()).await;
    let reason = "One pull request is enough for this.";
    let person = f.person_token().await;
    f.ok(
        &person,
        "reject_split",
        json!({"task": f.key(task).await, "reason": reason}),
    )
    .await;

    assert!(f.others_than(task).await.is_empty(), "nothing is created");
    assert_eq!(
        f.proposals(task).await,
        vec![("dismissed".to_string(), Some(reason.to_string()))]
    );
    let again = f.live_run(task).await.expect("the planner runs again");
    assert_ne!(again, first);
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(again)
            .await
            .unwrap()
            .agent_id,
        f.architect
    );
    let input = f.input(again).await;
    assert!(
        input["blocked_answer"]["answer"]
            .as_str()
            .is_some_and(|answer| answer.contains(reason)),
        "{}",
        input["blocked_answer"]
    );
    assert!(
        f.try_accept(task).await.is_err(),
        "a rejected split is closed"
    );
    assert!(f.others_than(task).await.is_empty());
}

/// Done when 4: a proposed `after` link holds its sub-task back until the
/// other merges, though they are in different repositories.
#[tokio::test]
async fn a_proposed_after_link_holds_its_sub_task_until_the_other_merges() {
    let f = fixture().await;
    let task = f.file("Store the plus sign", "").await;
    f.propose_and_plan(
        task,
        json!([
            {"title": "Read it in the storefront", "plan": WEB_PLAN, "repository": "web"},
            {"title": "Add the column", "plan": COLUMN_PLAN, "repository": "api", "after": "1"}
        ]),
    )
    .await;
    let (question, _) = f.pinned(task).await.expect("the proposal is pinned");
    let line = question
        .lines()
        .find(|line| line.contains("Add the column"))
        .unwrap_or_else(|| panic!("{question}"));
    assert!(
        line.contains("after 1"),
        "the proposal lists the link: {line}"
    );

    f.accept(task).await;
    let subs = f.sub_tasks(task).await;
    let (web, api) = (subs[0], subs[1]);
    assert_eq!(
        f.links_from(api).await,
        vec![("after".to_string(), web), ("part_of".to_string(), task)]
    );
    assert!(f.live_run(web).await.is_some(), "the first one starts");
    assert_eq!(f.run_count(api).await, 0, "held by its after link");

    f.merge(web).await;
    assert!(
        f.live_run(api).await.is_some(),
        "released by the merge: {:?}",
        f.server_comments(api).await
    );
}

/// Done when 5, at the call: `propose_split` refuses another task, too many
/// or too few sub-tasks, an unknown or missing repository, and an `after`
/// that does not point back; each refusal records nothing.
#[tokio::test]
async fn propose_split_refuses_what_it_cannot_record() {
    let f = fixture().await;
    let task = f.file("Store the plus sign", "").await;
    let other = f.file("Something else", "").await;
    let run = f.plan(task).await;
    let token = f.run_token(run).await;
    let nine: Vec<Value> = (0..9)
        .map(|i| json!({"title": format!("Part {i}"), "plan": "Do it.", "repository": "api"}))
        .collect();
    let part = |title: &str, repository: Value, after: Value| {
        let mut entry = json!({"title": title, "plan": "Do it."});
        if !repository.is_null() {
            entry["repository"] = repository;
        }
        if !after.is_null() {
            entry["after"] = after;
        }
        entry
    };
    let cases: Vec<(&str, Value, &str)> = vec![
        ("more than 8 sub-tasks", Value::Array(nine), "8"),
        (
            "a single sub-task",
            json!([part("Only", json!("api"), Value::Null)]),
            "",
        ),
        (
            "an unknown repository",
            json!([
                part("A", json!("mobile"), Value::Null),
                part("B", json!("api"), Value::Null)
            ]),
            "web",
        ),
        (
            "no repository in a project of three",
            json!([
                part("A", Value::Null, Value::Null),
                part("B", json!("api"), Value::Null)
            ]),
            "",
        ),
        (
            "an after that is not earlier",
            json!([
                part("A", json!("api"), json!("2")),
                part("B", json!("web"), Value::Null)
            ]),
            "",
        ),
        (
            "an after on itself",
            json!([
                part("A", json!("api"), Value::Null),
                part("B", json!("web"), json!("2"))
            ]),
            "",
        ),
        (
            "an after naming no sub-task",
            json!([
                part("A", json!("api"), Value::Null),
                part("B", json!("web"), json!("SHP-999"))
            ]),
            "",
        ),
    ];
    for (case, sub_tasks, names) in cases {
        let refusal = f
            .call(
                &token,
                "propose_split",
                json!({"sub_tasks": sub_tasks, "reason": "Parts."}),
            )
            .await
            .expect_err(&format!("{case} must be refused"));
        assert!(refusal.contains(names), "{case}: {refusal}");
    }
    let refusal = f
        .call(
            &token,
            "propose_split",
            json!({"sub_tasks": three_parts(), "reason": "Parts.", "task": f.key(other).await}),
        )
        .await
        .expect_err("another task must be refused");
    assert!(!refusal.trim().is_empty());
    f.verdict(run, "done").await;
    f.finish_planning(run).await;
    assert!(
        f.proposals(task).await.is_empty(),
        "a refused call records nothing"
    );
    assert!(f.proposals(other).await.is_empty());
    assert!(f.others_than(task).await.iter().all(|t| *t == other));
}

/// Done when 5, at the call: a task whose run wrote to a checkout is past
/// planning, and a sub-task cannot be split.
#[tokio::test]
async fn propose_split_refuses_written_work_and_a_sub_task() {
    let f = fixture().await;
    let wrote = f.file("Already built", "").await;
    let run = f.plan(wrote).await;
    sqlx::query("update runs set repo_id = ?, head_bookmark = 'issue/x/head/1' where id = ?")
        .bind(f.api)
        .bind(run)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let refusal = f
        .propose(run, three_parts())
        .await
        .expect_err("written work is not a planning turn");
    assert!(!refusal.trim().is_empty());

    let task = f.file("Store the plus sign", "").await;
    f.propose_and_plan(task, three_parts()).await;
    f.accept(task).await;
    let sub = f.sub_tasks(task).await[0];
    let sub_run = f.live_run(sub).await.expect("the first sub-task's turn");
    let refusal = f
        .propose(sub_run, three_parts())
        .await
        .expect_err("a sub-task cannot be split");
    assert!(refusal.contains("sub-task"), "{refusal}");
    assert!(refusal.contains("cannot be split"), "{refusal}");
    assert!(
        refusal.contains(&f.key(task).await),
        "names the parent: {refusal}"
    );
    assert!(f.proposals(sub).await.is_empty());
}

/// Done when 5, at the turn's end: a split recorded by a turn that left no
/// plan is dropped with a Server comment, and the turn hands on as usual.
#[tokio::test]
async fn a_split_from_a_turn_without_a_plan_is_dropped_with_a_comment() {
    let f = fixture().await;
    let task = f.file("Store the plus sign", "").await;
    let run = f.plan(task).await;
    f.choose_with(run, "api", Value::Null).await.unwrap();
    f.propose(run, three_parts()).await.unwrap();
    f.verdict(run, "done").await;
    let status = f
        .complete(
            run,
            json!({"status": "succeeded", "body": "Thought about it."}),
        )
        .await;
    assert_eq!(status, 200);

    assert!(f.proposals(task).await.is_empty(), "nothing is proposed");
    assert!(f.others_than(task).await.is_empty(), "nothing is created");
    let issue = IssueService::new(&f.engine.db).get(task).await.unwrap();
    assert_eq!(issue.status, "in_progress", "the turn handed on");
    assert_eq!(issue.repo_id, Some(f.api), "its choice still holds");
    assert!(
        f.server_comments(task)
            .await
            .iter()
            .any(|c| c.contains("sub-task") && c.contains("Nothing was proposed")),
        "{:?}",
        f.comments(task).await
    );
}

/// Done when 6: a person sends a parent back to planning. The turn is given
/// the sub-tasks and whether each has started; an accepted re-split leaves the
/// started one alone and replaces the two that never started.
#[tokio::test]
async fn planning_a_parent_again_replaces_only_the_sub_tasks_that_have_not_started() {
    let f = fixture().await;
    let task = f.file("Store the plus sign", "").await;
    f.propose_and_plan(
        task,
        json!([
            {"title": "Storefront", "plan": WEB_PLAN, "repository": "web"},
            {"title": "Docs", "plan": DOCS_PLAN, "repository": "docs", "after": "1"},
            {"title": "Column", "plan": COLUMN_PLAN, "repository": "api", "after": "1"}
        ]),
    )
    .await;
    f.accept(task).await;
    let old = f.sub_tasks(task).await;
    let (started, docs, api) = (old[0], old[1], old[2]);
    assert!(f.live_run(started).await.is_some());
    assert_eq!(f.run_count(docs).await + f.run_count(api).await, 0);
    let started_key = f.key(started).await;

    let person = f.person_token().await;
    f.ok(&person, "plan_again", json!({"task": f.key(task).await}))
        .await;
    let run = f
        .live_run(task)
        .await
        .expect("a planning turn on the parent");
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(run)
            .await
            .unwrap()
            .agent_id,
        f.architect
    );
    let input = f.input(run).await;
    let listed = input["sub_tasks"]
        .as_array()
        .unwrap_or_else(|| panic!("no sub_tasks: {input}"));
    let keys: Vec<&str> = listed.iter().map(|s| s["key"].as_str().unwrap()).collect();
    assert_eq!(
        keys,
        vec![started_key.as_str(), &f.key(docs).await, &f.key(api).await]
    );
    let flags: Vec<bool> = listed.iter().map(|s| s["started"] == true).collect();
    assert_eq!(flags, vec![true, false, false], "{input}");
    assert_eq!(listed[0]["status"], "todo", "{input}");

    f.propose(
        run,
        json!([
            {"title": "Docs, planned again", "plan": DOCS_PLAN, "repository": "docs", "after": started_key},
            {"title": "Column, planned again", "plan": COLUMN_PLAN, "repository": "api"}
        ]),
    )
    .await
    .unwrap();
    f.verdict(run, "done").await;
    f.finish_planning(run).await;
    let (question, _) = f.pinned(task).await.expect("the re-split is pinned");
    let keeps = question
        .lines()
        .find(|line| line.contains("Keeps:"))
        .unwrap_or_else(|| panic!("{question}"));
    assert!(keeps.contains(&started_key), "{keeps}");
    assert!(
        keeps.contains(&f.key(docs).await) && keeps.contains(&f.key(api).await),
        "names what it replaces: {keeps}"
    );

    let accepted = f.accept(task).await;
    let mut cancelled = keys_of(&accepted["cancelled"]);
    cancelled.sort();
    let mut expected = vec![f.key(docs).await, f.key(api).await];
    expected.sort();
    assert_eq!(cancelled, expected, "{accepted}");
    let issues = IssueService::new(&f.engine.db);
    assert_eq!(
        issues.get(started).await.unwrap().status,
        "todo",
        "left alone"
    );
    assert!(f.live_run(started).await.is_some(), "its run goes on");
    for gone in [docs, api] {
        assert_eq!(issues.get(gone).await.unwrap().status, "cancelled");
    }
    let mut live = Vec::new();
    for sub in f.sub_tasks(task).await {
        let issue = issues.get(sub).await.unwrap();
        if issue.status != "cancelled" {
            live.push(issue.title);
        }
    }
    assert_eq!(
        live,
        vec!["Storefront", "Docs, planned again", "Column, planned again"]
    );
    assert_ne!(issues.get(task).await.unwrap().status, "done");
}

fn keys_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v["key"].as_str().unwrap().to_string())
        })
        .collect()
}

/// Done when 7: `choose_repository` with `others` goes through the same
/// proposal: nothing exists when the turn ends, and a person's accept files
/// the sub-tasks.
#[tokio::test]
async fn choose_repository_with_others_creates_nothing_until_a_person_accepts() {
    let f = fixture().await;
    let task = f.file("Accept plus signs", "").await;
    let run = f.plan(task).await;
    f.choose_with(run, "api", web_before()).await.unwrap();
    f.verdict(run, "done").await;
    f.finish_planning(run).await;

    assert!(
        f.others_than(task).await.is_empty(),
        "nothing before accept"
    );
    let issue = IssueService::new(&f.engine.db).get(task).await.unwrap();
    assert_eq!(issue.status, "blocked");
    let (question, _) = f.pinned(task).await.expect("the proposal is pinned");
    assert!(
        at(&question, "Accept plus signs (web)") < at(&question, "Accept plus signs (api)"),
        "web merges first: {question}"
    );
    assert_eq!(f.proposals(task).await, vec![("open".to_string(), None)]);

    f.accept(task).await;
    let subs = f.sub_tasks(task).await;
    assert_eq!(
        subs,
        vec![
            f.follow_up(task, f.web).await,
            f.follow_up(task, f.api).await
        ]
    );
}

/// A split can be accepted only while the task waits on it: once a person
/// moved the task on, accept is refused and the proposal is dismissed.
#[tokio::test]
async fn accepting_a_split_on_a_task_that_moved_on_is_refused() {
    let f = fixture().await;
    let task = f.file("Store the plus sign", "").await;
    f.propose_and_plan(task, three_parts()).await;
    f.engine.move_to(task, IssueStatus::Backlog).await.unwrap();
    let refusal = f.try_accept(task).await.expect_err("the task moved on");
    assert!(refusal.contains("moved on"), "{refusal}");
    assert!(f.others_than(task).await.is_empty());
    let proposals = f.proposals(task).await;
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].0, "dismissed", "{proposals:?}");
}
