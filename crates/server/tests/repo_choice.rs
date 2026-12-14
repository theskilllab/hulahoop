//! Acceptance tests for "a task's first turn chooses its repository; nobody
//! picks one" (see the task's plan).
//!
//! The contract these tests fix:
//! - A task filed in a project with two or more repositories starts with no
//!   repository; a project with exactly one assigns it at once.
//! - While the repository is open (no repository, project has 2+), a run is
//!   offered `choose_repository(repository, reason)`; otherwise it is not.
//! - The choice is recorded by the tool and applied when the turn hands the
//!   task on (succeeded, verdict, no question). Every later turn then gets a
//!   checkout there, and the pull request is opened there.
//! - A handover without a choice, or a question, blocks the task with the
//!   repositories listed.
//! - Moving the task back to the status the choice was made in, before
//!   anything was written to a checkout, gives the choice back.

use chrono::{Duration, Utc};
use hulahoop_core::IssueStatus;
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::{IssueService, RunService};
use hulahoop_server::skills::NO_REPOSITORY;
use hulahoop_server::tasks::NewIssue;
use hulahoop_server::{auth, gql};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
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
    architect: Uuid,
    developer: Uuid,
    /// Project "Shop": `api` (base `main`) and `web` (base `trunk`).
    shop: Uuid,
    api: Uuid,
    web: Uuid,
    /// Project "Solo": one repository, `solo`.
    solo_project: Uuid,
    solo: Uuid,
    /// Project "Empty": no repository.
    empty_project: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-repo-choice-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let then = Utc::now() - Duration::minutes(10);
    let (shop, solo_project, empty_project) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    for (id, name, prefix) in [
        (shop, "Shop", "SHP"),
        (solo_project, "Solo", "SOL"),
        (empty_project, "Empty", "EMP"),
    ] {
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
    let (api, web, solo) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    // `api` is linked first, so it is the one today's code would hand out.
    for (minute, id, project, name, base, description) in [
        (0, api, shop, "api", "main", "The billing API."),
        (1, web, shop, "web", "trunk", "The storefront."),
        (2, solo, solo_project, "solo", "main", "The only one."),
    ] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, description, created_at, onboarded_at) values (?,?,?,?,?,'1',?,?, '2026-01-01T00:00:00Z')")
            .bind(id).bind(project).bind(name).bind(format!("/srv/{name}"))
            .bind(base).bind(description).bind(then + Duration::minutes(minute))
            .execute(&db.pool).await.unwrap();
    }
    let (architect, developer) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [(architect, "Architect"), (developer, "Developer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        // Every agent has passed its probe everywhere, so a run can start in
        // whichever repository is chosen.
        for repo in [api, web, solo] {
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
        developer,
        shop,
        api,
        web,
        solo_project,
        solo,
        empty_project,
    }
}

impl Fixture {
    /// Files a task the way a person does, naming no repository.
    async fn file(&self, project: Option<Uuid>, title: &str, body: &str) -> Uuid {
        self.engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: project,
                title: title.into(),
                body: body.into(),
                ..NewIssue::default()
            })
            .await
            .unwrap()
            .id
    }

    /// A task of Shop whose repository is open. Filed as a person files it;
    /// the repository is cleared by hand so each test below fails for its own
    /// criterion and not for the creation rule.
    async fn open_task(&self, body: &str) -> Uuid {
        let task = self.file(Some(self.shop), "A shop task", body).await;
        sqlx::query("update issues set repo_id = null where id = ?")
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        task
    }

    async fn repo_of(&self, task: Uuid) -> Option<Uuid> {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .repo_id
    }

    async fn status(&self, task: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .status
    }

    /// The task's live run, if any.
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

    /// The prompt a run is given, with every run of whitespace made one space,
    /// so a hard-wrapped sentence reads as one line.
    async fn prompt(&self, run: Uuid) -> String {
        let spec = self.spec(run).await;
        let prompt = spec["prompt"]
            .as_str()
            .unwrap_or_else(|| panic!("the spec carries no prompt: {spec}"));
        prompt.split_whitespace().collect::<Vec<_>>().join(" ")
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

    async fn tool_names(&self, bearer: &str) -> Vec<String> {
        let body = self.rpc(bearer, "tools/list", json!({})).await;
        body["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools: {body}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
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

    async fn choose(&self, run: Uuid, repository: &str, reason: &str) -> Value {
        let token = self.run_token(run).await;
        self.ok(
            &token,
            "choose_repository",
            json!({"repository": repository, "reason": reason}),
        )
        .await
    }

    async fn verdict(&self, run: Uuid, verdict: &str) {
        let token = self.run_token(run).await;
        self.ok(&token, "record_verdict", json!({"verdict": verdict}))
            .await;
    }

    async fn complete(&self, run: Uuid, completion: Value) {
        let res = self
            .http
            .post(format!("{}/internal/runs/{run}/complete", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&completion)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
    }

    /// A turn that planned and changed nothing.
    async fn finish_planning(&self, run: Uuid) {
        self.complete(
            run,
            json!({"status": "succeeded", "body": "Planned it.", "plan": "# Plan\n\nDo it.\n"}),
        )
        .await;
    }

    /// A developer turn that committed a change: it publishes a head.
    async fn finish_building(&self, run: Uuid) {
        self.complete(
            run,
            json!({
                "status": "succeeded",
                "body": "Built it.",
                "commit": "0123456789abcdef0123456789abcdef01234567",
                "changed_paths": ["src/login.ts"],
                "diff": "diff --git a/src/login.ts b/src/login.ts\n--- a/src/login.ts\n+++ b/src/login.ts\n@@ -1 +1 @@\n-old\n+new\n",
            }),
        )
        .await;
    }

    async fn pinned(&self, task: Uuid) -> Option<String> {
        let id = IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .pinned_comment_id?;
        sqlx::query_scalar("select body from comments where id = ?")
            .bind(id)
            .fetch_optional(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn comments(&self, task: Uuid) -> Vec<String> {
        sqlx::query_scalar("select body from comments where issue_id = ? order by created_at")
            .bind(task)
            .fetch_all(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// The applied choice: `(repo_id, agent_id, reason, status)`.
    async fn choice_row(&self, task: Uuid) -> Option<(Uuid, Uuid, String, String)> {
        sqlx::query_as(
            "select repo_id, agent_id, reason, status from issue_repo_choices where issue_id = ?",
        )
        .bind(task)
        .fetch_optional(&self.engine.db.pool)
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

    async fn person_token(&self) -> String {
        let owner = self.engine.db.local_user_id().await.unwrap();
        auth::create_api_token(&self.engine.db, owner, "mcp")
            .await
            .unwrap()
            .1
    }

    /// Plans an open task to the point where the Developer's run is live in
    /// the chosen repository; returns that run.
    async fn chosen(&self, task: Uuid, repository: &str) -> Uuid {
        let planning = self.plan(task).await;
        self.choose(planning, repository, "The work is there.")
            .await;
        self.verdict(planning, "done").await;
        self.finish_planning(planning).await;
        let Some(run) = self.live_run(task).await else {
            panic!("no turn after the plan: {:?}", self.comments(task).await)
        };
        run
    }
}

/// Every repository name and its description appear in `text`.
fn lists_the_repositories(text: &str) {
    for needle in ["`api`", "The billing API.", "`web`", "The storefront."] {
        assert!(text.contains(needle), "`{needle}` is missing from: {text}");
    }
}

// --- Creation -----------------------------------------------------------------

/// A task starts without a repository when its project has more than one; a
/// project with exactly one still assigns it at once; none leaves it empty.
#[tokio::test]
async fn a_new_task_takes_a_repository_only_from_a_one_repository_project() {
    let f = fixture().await;
    let two = f.file(Some(f.shop), "Two", "").await;
    assert_eq!(
        f.repo_of(two).await,
        None,
        "a task in a two-repository project must start with no repository"
    );
    let one = f.file(Some(f.solo_project), "One", "").await;
    assert_eq!(f.repo_of(one).await, Some(f.solo));
    let none = f.file(Some(f.empty_project), "None", "").await;
    assert_eq!(f.repo_of(none).await, None);
    let no_project = f.file(None, "Loose", "").await;
    assert_eq!(f.repo_of(no_project).await, None);
}

/// Moving a task into a project follows the same rule.
#[tokio::test]
async fn moving_a_task_into_a_project_follows_the_same_rule() {
    let f = fixture().await;
    let task = f.file(None, "Loose", "").await;
    let shop = f.shop;
    f.gql(format!(
        r#"mutation {{ updateIssue(id: "{task}", projectId: "{shop}") {{ id }} }}"#
    ))
    .await
    .unwrap();
    assert_eq!(
        f.repo_of(task).await,
        None,
        "moved into a two-repository project, the task has no repository yet"
    );
    let solo = f.solo_project;
    f.gql(format!(
        r#"mutation {{ updateIssue(id: "{task}", projectId: "{solo}") {{ id }} }}"#
    ))
    .await
    .unwrap();
    assert_eq!(f.repo_of(task).await, Some(f.solo));
}

// --- The tool -----------------------------------------------------------------

/// `choose_repository` is offered only while the task's repository is open.
#[tokio::test]
async fn choose_repository_is_offered_only_while_the_repository_is_open() {
    let f = fixture().await;
    let open = f.open_task("").await;
    let run = f.plan(open).await;
    let token = f.run_token(run).await;
    assert!(
        f.tool_names(&token)
            .await
            .contains(&"choose_repository".to_string()),
        "an open task's run is offered choose_repository"
    );

    // A task that has a repository, a one-repository project, and no project.
    let placed = f.file(Some(f.shop), "Placed", "").await;
    sqlx::query("update issues set repo_id = ? where id = ?")
        .bind(f.api)
        .bind(placed)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let solo = f.file(Some(f.solo_project), "Solo", "").await;
    let loose = f.file(None, "Loose", "").await;
    for task in [placed, solo, loose] {
        let run = f.plan(task).await;
        let token = f.run_token(run).await;
        assert!(
            !f.tool_names(&token)
                .await
                .contains(&"choose_repository".to_string()),
            "a task whose repository is not open is not offered the tool"
        );
        let refused = f
            .call(
                &token,
                "choose_repository",
                json!({"repository": "web", "reason": "Because."}),
            )
            .await
            .expect_err("an ineligible run's call is refused");
        assert!(refused.contains("no tool named"), "{refused}");
    }

    // A person is never offered it: there is no repository picker.
    let person = f.person_token().await;
    assert!(!f
        .tool_names(&person)
        .await
        .contains(&"choose_repository".to_string()));
}

/// The tool refuses an unknown name and lists the valid ones, so the agent
/// can correct itself; a name in another case is the same repository.
#[tokio::test]
async fn an_unknown_name_is_refused_with_the_valid_ones() {
    let f = fixture().await;
    let task = f.open_task("").await;
    let run = f.plan(task).await;
    let token = f.run_token(run).await;

    let refused = f
        .call(
            &token,
            "choose_repository",
            json!({"repository": "frontend", "reason": "It is the UI."}),
        )
        .await
        .expect_err("an unknown name is refused");
    assert!(refused.contains("frontend"), "{refused}");
    assert!(
        refused.contains("api") && refused.contains("web"),
        "the refusal lists the valid names: {refused}"
    );

    let empty = f
        .call(
            &token,
            "choose_repository",
            json!({"repository": "web", "reason": "   "}),
        )
        .await
        .expect_err("an empty reason is refused");
    assert!(!empty.is_empty());

    let recorded = f
        .ok(
            &token,
            "choose_repository",
            json!({"repository": "WEB", "reason": "The login page lives in web."}),
        )
        .await;
    assert_eq!(recorded["recorded"], "repository", "{recorded}");
    assert_eq!(recorded["repository"], "web", "{recorded}");
    // Recording does not act: the task has no repository until the turn ends.
    assert_eq!(f.repo_of(task).await, None);

    // A later call replaces an earlier one.
    f.ok(
        &token,
        "choose_repository",
        json!({"repository": "api", "reason": "On second thought, the API."}),
    )
    .await;
    f.verdict(run, "done").await;
    f.finish_planning(run).await;
    assert_eq!(f.repo_of(task).await, Some(f.api));
}

// --- Done when ----------------------------------------------------------------

/// Done when: in a project with two repositories, a task whose description is
/// about the second one is planned, lands in the second repository, and opens
/// its pull request there, with nobody having picked a repository.
#[tokio::test]
async fn a_task_about_the_second_repository_lands_there_and_opens_its_pull_request_there() {
    let f = fixture().await;
    // Filed as a person files it: no repository named.
    let task = f
        .file(
            Some(f.shop),
            "The storefront's login page rejects valid emails",
            "On the storefront, an email with a plus sign is refused at login.",
        )
        .await;
    assert_eq!(f.repo_of(task).await, None, "nobody picked a repository");

    let planning = f.plan(task).await;
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(planning)
            .await
            .unwrap()
            .repo_id,
        None,
        "the planning turn runs without a checkout"
    );
    f.choose(planning, "web", "The login page is the storefront's.")
        .await;
    f.verdict(planning, "done").await;
    f.finish_planning(planning).await;

    // Hulahoop assigned it, and recorded that the Architect chose it.
    assert_eq!(f.repo_of(task).await, Some(f.web));
    let (repo, agent, reason, status) = f.choice_row(task).await.expect("the choice is recorded");
    assert_eq!(repo, f.web);
    assert_eq!(agent, f.architect);
    assert_eq!(reason, "The login page is the storefront's.");
    assert_eq!(status, "todo");

    // Every later turn gets a checkout there.
    assert_eq!(f.status(task).await, "in_progress");
    let building = f
        .live_run(task)
        .await
        .expect("the Developer's turn started");
    let run = RunService::new(&f.engine.db).get(building).await.unwrap();
    assert_eq!(run.agent_id, f.developer);
    assert_eq!(run.repo_id, Some(f.web));
    assert_eq!(run.base_bookmark, "trunk", "web's base, not api's");
    let spec = f.spec(building).await;
    assert_eq!(spec["repo_id"], f.web.to_string(), "{spec}");

    // Its pull request is opened there.
    f.verdict(building, "done").await;
    f.finish_building(building).await;
    assert_eq!(f.status(task).await, "in_review");
    let open_pr: Vec<Uuid> = sqlx::query_scalar(
        "select repo_id from runner_jobs where issue_id = ? and kind = 'open_pr'",
    )
    .bind(task)
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(open_pr, vec![f.web]);
}

/// Done when: a task that names its repository in the description lands there.
/// The first turn is told to follow a repository the description names, and
/// what each repository is for.
#[tokio::test]
async fn a_task_that_names_its_repository_lands_there() {
    let f = fixture().await;
    let task = f
        .file(
            Some(f.shop),
            "Rename the checkout button",
            "This belongs in the web repository.",
        )
        .await;
    let planning = f.plan(task).await;

    let prompt = f.prompt(planning).await;
    assert!(prompt.contains("choose_repository"), "{prompt}");
    assert!(
        prompt.contains("If the task's description, a comment or an answer names the repository, choose that one"),
        "the prompt tells the turn to follow a named repository: {prompt}"
    );
    lists_the_repositories(&prompt);
    let no_repository = NO_REPOSITORY
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !prompt.contains(&no_repository),
        "a turn that chooses is not told the task belongs to no repository"
    );

    f.choose(planning, "Web", "The description names it.").await;
    f.verdict(planning, "done").await;
    f.finish_planning(planning).await;
    assert_eq!(f.repo_of(task).await, Some(f.web));
    let building = f
        .live_run(task)
        .await
        .expect("the Developer's turn started");
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(building)
            .await
            .unwrap()
            .repo_id,
        Some(f.web)
    );
}

/// Done when: a project with one repository behaves exactly as before. The
/// task has its repository from the start, no turn is offered the tool or
/// told to choose, and a handover needs no choice.
#[tokio::test]
async fn a_one_repository_project_behaves_as_before() {
    let f = fixture().await;
    let task = f.file(Some(f.solo_project), "Solo work", "").await;
    assert_eq!(f.repo_of(task).await, Some(f.solo));
    let planning = f.plan(task).await;
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(planning)
            .await
            .unwrap()
            .repo_id,
        Some(f.solo)
    );
    let token = f.run_token(planning).await;
    assert!(!f
        .tool_names(&token)
        .await
        .contains(&"choose_repository".to_string()));
    assert!(!f.prompt(planning).await.contains("choose_repository"));

    f.verdict(planning, "done").await;
    f.finish_planning(planning).await;
    assert_eq!(f.status(task).await, "in_progress");
    assert_eq!(f.repo_of(task).await, Some(f.solo));
    assert!(f.choice_row(task).await.is_none());
    let building = f
        .live_run(task)
        .await
        .expect("the Developer's turn started");
    f.verdict(building, "done").await;
    f.finish_building(building).await;
    assert_eq!(f.status(task).await, "in_review");
    let open_pr: Vec<Uuid> = sqlx::query_scalar(
        "select repo_id from runner_jobs where issue_id = ? and kind = 'open_pr'",
    )
    .bind(task)
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(open_pr, vec![f.solo]);
}

// --- When it cannot choose ------------------------------------------------------

/// A turn that ends with a verdict and no choice blocks the task with a
/// question for a person, listing the repositories. The answer gives the
/// status's turn back, and that turn chooses.
#[tokio::test]
async fn a_handover_without_a_choice_blocks_the_task_with_the_repositories_listed() {
    let f = fixture().await;
    let task = f.open_task("").await;
    let planning = f.plan(task).await;
    f.verdict(planning, "done").await;
    f.finish_planning(planning).await;

    assert_eq!(f.status(task).await, "blocked");
    assert_eq!(f.repo_of(task).await, None);
    assert!(f.live_run(task).await.is_none(), "no turn starts nowhere");
    let pinned = f.pinned(task).await.expect("a pinned note for a person");
    lists_the_repositories(&pinned);

    f.engine
        .resume_issue(task, "It belongs in web.")
        .await
        .unwrap();
    assert_eq!(f.status(task).await, "todo");
    let again = f
        .live_run(task)
        .await
        .expect("the answer starts the turn again");
    let run = RunService::new(&f.engine.db).get(again).await.unwrap();
    assert_eq!(run.agent_id, f.architect);
    assert_eq!(run.repo_id, None);
    let token = f.run_token(again).await;
    assert!(f
        .tool_names(&token)
        .await
        .contains(&"choose_repository".to_string()));
    let input: Value = serde_json::from_str(
        &fs::read_to_string(Path::new(&run.artifact_dir).join("input.json")).unwrap(),
    )
    .unwrap();
    assert!(
        input["blocked_answer"]["answer"]
            .as_str()
            .is_some_and(|answer| answer.contains("It belongs in web.")),
        "{}",
        input["blocked_answer"]
    );
}

/// A turn that asks ("the work belongs in none of them") blocks the task, its
/// question carries the repository list, and a choice it also recorded is not
/// applied.
#[tokio::test]
async fn a_question_while_choosing_lists_the_repositories_and_applies_nothing() {
    let f = fixture().await;
    let task = f.open_task("").await;
    let planning = f.plan(task).await;
    let token = f.run_token(planning).await;
    f.ok(
        &token,
        "ask_question",
        json!({"question": "This reads like a third service; which repository is it?"}),
    )
    .await;
    f.choose(planning, "web", "A guess.").await;
    f.finish_planning(planning).await;

    assert_eq!(f.status(task).await, "blocked");
    assert_eq!(f.repo_of(task).await, None);
    assert!(f.choice_row(task).await.is_none());
    let pinned = f.pinned(task).await.expect("the question is pinned");
    assert!(pinned.contains("which repository is it?"), "{pinned}");
    lists_the_repositories(&pinned);
}

/// A turn that fails, or is cancelled, leaves the repository open even when it
/// recorded a choice.
#[tokio::test]
async fn a_failed_or_cancelled_turn_leaves_the_repository_open() {
    let f = fixture().await;
    let failed = f.open_task("").await;
    let run = f.plan(failed).await;
    f.choose(run, "web", "The storefront.").await;
    f.verdict(run, "done").await;
    f.complete(
        run,
        json!({"status": "failed", "error": "the model went away", "body": ""}),
    )
    .await;
    assert_eq!(f.repo_of(failed).await, None);
    assert!(f.choice_row(failed).await.is_none());

    let cancelled = f.open_task("").await;
    let run = f.plan(cancelled).await;
    f.choose(run, "web", "The storefront.").await;
    f.verdict(run, "done").await;
    f.engine.cancel_run(run).await.unwrap();
    f.finish_planning(run).await;
    assert_eq!(f.repo_of(cancelled).await, None);
    assert!(f.choice_row(cancelled).await.is_none());
}

// --- Correcting a wrong choice ----------------------------------------------------

/// Moving the task back to the status the choice was made in, before anything
/// was written to a checkout, gives the choice back: the task is planned again
/// without a repository, and the old checkout is cleaned up.
#[tokio::test]
async fn moving_back_before_anything_was_written_gives_the_choice_back() {
    let f = fixture().await;
    let task = f.open_task("").await;
    let building = f.chosen(task, "api").await;
    assert_eq!(f.repo_of(task).await, Some(f.api));
    f.engine.cancel_run(building).await.unwrap();

    f.engine.move_to(task, IssueStatus::Todo).await.unwrap();
    assert_eq!(f.repo_of(task).await, None, "the choice is given back");
    assert!(f.choice_row(task).await.is_none());
    let cleanups: i64 = sqlx::query_scalar(
        "select count(*) from runner_jobs where issue_id = ? and repo_id = ? and kind = 'cleanup' and json_extract(payload, '$.reason') = 'moved'",
    )
    .bind(task)
    .bind(f.api)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(cleanups, 1, "the old checkout is cleaned up");

    let again = f
        .live_run(task)
        .await
        .expect("the status's turn plans again");
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(again)
            .await
            .unwrap()
            .repo_id,
        None
    );
    let token = f.run_token(again).await;
    assert!(f
        .tool_names(&token)
        .await
        .contains(&"choose_repository".to_string()));
    f.choose(again, "web", "The person's comment says web.")
        .await;
    f.verdict(again, "done").await;
    f.finish_planning(again).await;
    assert_eq!(f.repo_of(task).await, Some(f.web));
}

/// Once a turn has written to a checkout, the task's repository does not change.
#[tokio::test]
async fn once_a_head_is_published_the_repository_is_fixed() {
    let f = fixture().await;
    let task = f.open_task("").await;
    let building = f.chosen(task, "api").await;
    f.verdict(building, "done").await;
    f.finish_building(building).await;
    assert_eq!(f.status(task).await, "in_review");

    f.engine.move_to(task, IssueStatus::Todo).await.unwrap();
    assert_eq!(f.repo_of(task).await, Some(f.api));
    assert!(f.choice_row(task).await.is_some());
    let again = f.live_run(task).await.expect("the Architect plans again");
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(again)
            .await
            .unwrap()
            .repo_id,
        Some(f.api)
    );
    let token = f.run_token(again).await;
    assert!(!f
        .tool_names(&token)
        .await
        .contains(&"choose_repository".to_string()));
}

// --- Shown on the task --------------------------------------------------------------

/// `read_task` names the repository and, for an agent's choice, who chose it
/// and why; GraphQL gives the task panel the same.
#[tokio::test]
async fn the_task_shows_its_repository_and_that_an_agent_chose_it() {
    let f = fixture().await;
    let chosen = f.open_task("").await;
    f.chosen(chosen, "web").await;
    let open = f.open_task("").await;
    let solo = f.file(Some(f.solo_project), "Solo", "").await;
    let person = f.person_token().await;

    let keys: Vec<(Uuid, String)> = {
        let mut keys = Vec::new();
        for task in [chosen, open, solo] {
            keys.push((
                task,
                IssueService::new(&f.engine.db)
                    .get(task)
                    .await
                    .unwrap()
                    .issue_key,
            ));
        }
        keys
    };

    let read = f.ok(&person, "read_task", json!({"task": keys[0].1})).await;
    assert_eq!(read["repository"]["name"], "web", "{read}");
    assert_eq!(read["repository"]["chosen_by"], "Architect", "{read}");
    assert_eq!(read["repository"]["reason"], "The work is there.", "{read}");
    let read = f.ok(&person, "read_task", json!({"task": keys[1].1})).await;
    assert!(read.get("repository").is_some_and(Value::is_null), "{read}");
    let read = f.ok(&person, "read_task", json!({"task": keys[2].1})).await;
    assert_eq!(read["repository"]["name"], "solo", "{read}");
    assert!(read["repository"]["chosen_by"].is_null(), "{read}");

    let fields = "repoName repoOpen repoChoice { agent reason createdAt }";
    let issue = |task: Uuid| format!(r#"{{ issue(id: "{task}") {{ {fields} }} }}"#);
    let data = f.gql(issue(chosen)).await.unwrap();
    assert_eq!(data["issue"]["repoName"], "web");
    assert_eq!(data["issue"]["repoOpen"], false);
    assert_eq!(data["issue"]["repoChoice"]["agent"], "Architect");
    assert_eq!(data["issue"]["repoChoice"]["reason"], "The work is there.");
    let data = f.gql(issue(open)).await.unwrap();
    assert!(data["issue"]["repoName"].is_null());
    assert_eq!(data["issue"]["repoOpen"], true);
    assert!(data["issue"]["repoChoice"].is_null());
    let data = f.gql(issue(solo)).await.unwrap();
    assert_eq!(data["issue"]["repoName"], "solo");
    assert_eq!(data["issue"]["repoOpen"], false);
    assert!(data["issue"]["repoChoice"].is_null());
}

// --- An empty repository and GitHub names ---------------------------------------

impl Fixture {
    /// Puts `repo` on GitHub as `full_name`.
    async fn on_github(&self, repo: Uuid, full_name: &str) {
        sqlx::query("update repos set remote_url = ? where id = ?")
            .bind(format!("https://github.com/{full_name}.git"))
            .bind(repo)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// Records `repo` as having no files on its base, with `description`.
    async fn empty_with(&self, repo: Uuid, description: Option<&str>) {
        sqlx::query("update repos set base_empty = 1, description = ? where id = ?")
            .bind(description)
            .bind(repo)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// The run's input file, as the runner hands it to the agent.
    async fn input(&self, run: Uuid) -> Value {
        let spec = self.spec(run).await;
        let path = spec["input_path"]
            .as_str()
            .unwrap_or_else(|| panic!("the spec names no input file: {spec}"));
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }
}

/// Done when "the choosing agent's list … shows a GitHub repository's full
/// name": a GitHub repository's line carries `owner/name`, a local one's does
/// not.
#[tokio::test]
async fn the_choosing_list_shows_a_github_repositorys_full_name() {
    let f = fixture().await;
    f.on_github(f.web, "theskilllab/hulahoop-web").await;
    let task = f.open_task("").await;
    let run = f.plan(task).await;
    let prompt = f.prompt(run).await;
    assert!(
        prompt.contains("- `web` (`theskilllab/hulahoop-web`): The storefront."),
        "{prompt}"
    );
    assert!(prompt.contains("- `api`: The billing API."), "{prompt}");
}

/// Done when "the choosing agent's list says an empty repository is empty":
/// with no description it says so instead of "no description yet", and with
/// one it adds it.
#[tokio::test]
async fn the_choosing_list_says_an_empty_repository_is_empty() {
    let f = fixture().await;
    f.empty_with(f.api, None).await;
    f.empty_with(f.web, Some("The storefront.")).await;
    let task = f.open_task("").await;
    let run = f.plan(task).await;
    let prompt = f.prompt(run).await;
    assert!(
        prompt.contains("- `api`: empty: it has no files yet"),
        "{prompt}"
    );
    assert!(
        prompt.contains("- `web`: The storefront. Empty: it has no files yet."),
        "{prompt}"
    );
    assert!(!prompt.contains("no description yet"), "{prompt}");
}

/// The run's `project_repos` say which repository is on GitHub, under what
/// name, and which is empty.
#[tokio::test]
async fn project_repos_carry_the_full_name_and_the_empty_state() {
    let f = fixture().await;
    f.on_github(f.web, "theskilllab/hulahoop-web").await;
    f.empty_with(f.web, Some("The storefront.")).await;
    let task = f.open_task("").await;
    let run = f.plan(task).await;
    let input = f.input(run).await;
    let entries = input["project_repos"]
        .as_array()
        .unwrap_or_else(|| panic!("no project_repos: {input}"));
    let named = |name: &str| {
        entries
            .iter()
            .find(|entry| entry["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} is missing: {input}"))
    };
    assert_eq!(named("web")["full_name"], "theskilllab/hulahoop-web");
    assert_eq!(named("web")["empty"], true);
    assert!(named("api")["full_name"].is_null(), "{input}");
    assert_eq!(named("api")["empty"], false);
}

/// A task that names its repository by its GitHub name matches it exactly,
/// in any case; the short name still works.
#[tokio::test]
async fn choose_repository_accepts_the_full_name() {
    let f = fixture().await;
    f.on_github(f.web, "theskilllab/hulahoop-web").await;
    let task = f.open_task("").await;
    let run = f.plan(task).await;
    for name in [
        "theskilllab/hulahoop-web",
        "THESKILLLAB/HULAHOOP-WEB",
        "Web",
    ] {
        let recorded = f.choose(run, name, "The site lives there.").await;
        assert_eq!(recorded["repository"], "web", "{name}: {recorded}");
    }
}

/// An `others` entry of a split may name a repository by its full name too.
#[tokio::test]
async fn a_split_entry_accepts_the_full_name() {
    let f = fixture().await;
    f.on_github(f.web, "theskilllab/hulahoop-web").await;
    let task = f.open_task("").await;
    let run = f.plan(task).await;
    let token = f.run_token(run).await;
    let recorded = f
        .call(
            &token,
            "choose_repository",
            json!({
                "repository": "api",
                "reason": "The work starts there.",
                "others": [{
                    "repository": "theskilllab/hulahoop-web",
                    "plan": "## Site\n\nShow it.\n",
                    "merge": "after",
                }],
            }),
        )
        .await
        .unwrap_or_else(|refusal| panic!("the full name was refused: {refusal}"));
    assert_eq!(recorded["repository"], "api", "{recorded}");
}

/// `propose_split` names a piece's repository by its full name as well.
#[tokio::test]
async fn propose_split_accepts_the_full_name() {
    let f = fixture().await;
    f.on_github(f.web, "theskilllab/hulahoop-web").await;
    let task = f.open_task("").await;
    let run = f.plan(task).await;
    let token = f.run_token(run).await;
    f.call(
        &token,
        "propose_split",
        json!({
            "reason": "The parts ship apart.",
            "sub_tasks": [
                {"title": "The API", "plan": "## API\n\nServe it.\n", "repository": "api"},
                {"title": "The site", "plan": "## Site\n\nShow it.\n", "repository": "theskilllab/hulahoop-web"},
            ],
        }),
    )
    .await
    .unwrap_or_else(|refusal| panic!("the full name was refused: {refusal}"));
}

/// `list_projects` gives a person (and Lumi) each project's repositories with
/// their id and what the app shows: GitHub name, base, whether it is empty, and why its
/// last fetch failed.
#[tokio::test]
async fn list_projects_lists_each_projects_repositories() {
    let f = fixture().await;
    f.on_github(f.web, "theskilllab/hulahoop-web").await;
    f.empty_with(f.web, Some("The storefront.")).await;
    let person = f.person_token().await;
    assert!(
        f.tool_names(&person)
            .await
            .contains(&"list_projects".to_string()),
        "a person is offered list_projects"
    );
    let listed = f.ok(&person, "list_projects", json!({})).await;
    let shop = listed["projects"]
        .as_array()
        .unwrap_or_else(|| panic!("no projects: {listed}"))
        .iter()
        .find(|project| project["name"] == "Shop")
        .cloned()
        .unwrap_or_else(|| panic!("Shop is missing: {listed}"));
    let repositories = shop["repositories"]
        .as_array()
        .unwrap_or_else(|| panic!("Shop lists no repositories: {shop}"));
    let named = |name: &str| {
        repositories
            .iter()
            .find(|entry| entry["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} is missing: {shop}"))
    };
    assert_eq!(
        named("web"),
        json!({"id": f.web, "name": "web", "full_name": "theskilllab/hulahoop-web", "base": "trunk", "empty": true, "problem": null})
    );
    assert_eq!(
        named("api"),
        json!({"id": f.api, "name": "api", "full_name": null, "base": "main", "empty": false, "problem": null})
    );
}
