//! The title and description of a task's pull request: the task's title and
//! the run's summary followed by the reviewer's verdict by default, or exactly
//! what an agent gave through `describe_pull_request` when a skill or the
//! repository sets a convention. Nothing in either names Hulahoop.
//!
//! The server composes both; the `open_pr` job's spec carries them final, and
//! the runner sends them as they are.

use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::{RunnerJobService, SkillService};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-tests";

/// The Developer builds in In progress and hands the task to a person.
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

const TITLE: &str = "Cart: keep the total in step";
const DESCRIPTION: &str = "The task's own description: the total drifts when an item is removed.";
const SUMMARY: &str = "Recomputed the total whenever the cart changes.";
const VERDICT: &str = "The total is right after every change I tried.";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    repo: Uuid,
    developer: Uuid,
    /// `SHP-1`, in progress in `shop`, no turn yet.
    task: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-pr-text-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let then = Utc::now() - Duration::minutes(10);
    let (project, repo, developer, task) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Shop','SHP',?)")
        .bind(project).bind(workspace).bind(then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, created_at, onboarded_at) values (?,?,'shop','/srv/shop','main','1',?,'2026-01-01T00:00:00Z')")
        .bind(repo).bind(project).bind(then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','opencode-go/model-x',?,?)")
        .bind(developer).bind(workspace).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'',?)")
        .bind(developer).bind(repo).bind(then)
        .execute(&db.pool).await.unwrap();
    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    // Inserted after the workflow, so no turn starts on its own: each test
    // starts the turns it needs.
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,?,'SHP-1',1,?,?,'in_progress',?,?)")
        .bind(task).bind(workspace).bind(project).bind(repo)
        .bind(TITLE).bind(DESCRIPTION).bind(then).bind(then)
        .execute(&engine.db.pool).await.unwrap();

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
        developer,
        task,
    }
}

impl Fixture {
    /// A Developer turn on the task, running, as the runner would have it.
    async fn turn(&self) -> Uuid {
        let run = Uuid::now_v7();
        let attempt: i64 = sqlx::query_scalar("select count(*) + 1 from runs where issue_id = ?")
            .bind(self.task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,?,'main','prompt',?,'running','opencode-go/model-x',?)")
            .bind(run).bind(self.task).bind(self.repo).bind(self.developer).bind(attempt)
            .bind(self.dir.join(format!("runs/{run}")).to_string_lossy().to_string())
            .bind(Utc::now())
            .execute(&self.engine.db.pool).await.unwrap();
        run
    }

    /// The run's spec, as the runner claims it.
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

    async fn token(&self, run: Uuid) -> String {
        let spec = self.spec(run).await;
        spec["mcp_token"]
            .as_str()
            .unwrap_or_else(|| panic!("the spec carries no mcp_token: {spec}"))
            .to_string()
    }

    /// `tools/call`: `Ok(json of the text block)` or `Err(the refusal's text)`.
    async fn call(&self, run: Uuid, tool: &str, arguments: Value) -> Result<Value, String> {
        let token = self.token(run).await;
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": tool, "arguments": arguments}});
        let res = self
            .http
            .post(format!("{}/mcp", self.base))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .bearer_auth(token)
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

    async fn describe(&self, run: Uuid, arguments: Value) -> Value {
        self.call(run, "describe_pull_request", arguments.clone())
            .await
            .unwrap_or_else(|refusal| panic!("{arguments} was refused: {refusal}"))
    }

    async fn refused(&self, run: Uuid, arguments: Value) -> String {
        match self
            .call(run, "describe_pull_request", arguments.clone())
            .await
        {
            Ok(result) => panic!("{arguments} should be refused: {result}"),
            Err(refusal) => refusal,
        }
    }

    /// What the task holds: `(pr_title, pr_description)`.
    async fn stored(&self) -> (Option<String>, Option<String>) {
        sqlx::query_as("select pr_title, pr_description from issues where id = ?")
            .bind(self.task)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// Ends the turn with `done`: with a commit it publishes a head, without
    /// one it changed nothing.
    async fn hand_over(&self, run: Uuid, summary: &str, commit: bool) {
        self.call(run, "record_verdict", json!({"verdict": "done"}))
            .await
            .unwrap();
        let mut completion = json!({"status": "succeeded", "body": summary});
        if commit {
            completion["commit"] = json!("0123456789abcdef0123456789abcdef01234567");
            completion["changed_paths"] = json!(["src/cart.rs"]);
            completion["diff"] = json!("diff --git a/src/cart.rs b/src/cart.rs\n--- a/src/cart.rs\n+++ b/src/cart.rs\n@@ -1 +1 @@\n-old\n+new\n");
        }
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

    /// The reviewer's verdict on `run`, as a finished review stores it.
    async fn reviewed(&self, run: Uuid, body: &str) {
        sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,null,'approved',?,?)")
            .bind(Uuid::now_v7()).bind(self.task).bind(run).bind(body).bind(Utc::now())
            .execute(&self.engine.db.pool).await.unwrap();
    }

    /// Claims jobs until the task's `open_pr` comes up: the job and its spec.
    async fn claim_open_pr(&self) -> Option<(Value, Value)> {
        for _ in 0..20 {
            let envelope: Value = self
                .http
                .post(format!("{}/internal/jobs/claim", self.base))
                .bearer_auth(SERVER_TOKEN)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if envelope.is_null() {
                return None;
            }
            if envelope["job"]["kind"] == "open_pr"
                && envelope["job"]["issue_id"] == json!(self.task.to_string())
            {
                return Some((envelope["job"].clone(), envelope["spec"].clone()));
            }
        }
        None
    }

    /// The `pull_request` object of the task's next `open_pr` spec.
    async fn pull_request(&self) -> Value {
        let (_, spec) = self
            .claim_open_pr()
            .await
            .expect("an open_pr job was queued for the task");
        spec["pull_request"].clone()
    }

    async fn queued_open_prs(&self) -> i64 {
        sqlx::query_scalar(
            "select count(*) from runner_jobs where issue_id = ? and kind = 'open_pr' and status = 'queued'",
        )
        .bind(self.task)
        .fetch_one(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// The task's pull request is open as #7 and carries `run`'s head.
    async fn pull_request_open_with(&self, run: Uuid) {
        let pool = &self.engine.db.pool;
        sqlx::query("update issues set pr_number = 7, pr_url = 'https://github.com/acme/shop/pull/7', pr_branch = 'shp-1-cart-keep-the-total-in-step' where id = ?")
            .bind(self.task).execute(pool).await.unwrap();
        // Claimed (or already done) by a test before; whichever it is, it ran.
        sqlx::query(
            "update runner_jobs set status = 'succeeded' where issue_id = ? and kind = 'open_pr'",
        )
        .bind(self.task)
        .execute(pool)
        .await
        .unwrap();
        let pushed: i64 = sqlx::query_scalar(
            "select count(*) from runner_jobs where issue_id = ? and kind = 'open_pr' and status = 'succeeded'",
        )
        .bind(self.task)
        .fetch_one(pool)
        .await
        .unwrap();
        if pushed == 0 {
            RunnerJobService::new(&self.engine.db)
                .queue(
                    self.repo,
                    Some(self.task),
                    "open_pr",
                    json!({ "run_id": run }),
                )
                .await
                .unwrap();
            sqlx::query("update runner_jobs set status = 'succeeded' where issue_id = ? and kind = 'open_pr'")
                .bind(self.task).execute(pool).await.unwrap();
        }
    }

    /// The task back in progress, as a person sends it back for a rework.
    async fn back_in_progress(&self) {
        sqlx::query("update issues set status = 'in_progress' where id = ?")
            .bind(self.task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// Reports a claimed `open_pr` job done, as the runner does after the push.
    async fn job_done(&self, job: &Value, run: Uuid) {
        let id = job["id"].as_str().expect("the job has an id");
        let res = self
            .http
            .post(format!("{}/internal/jobs/{id}/complete", self.base))
            .bearer_auth(SERVER_TOKEN)
            .json(&json!({"result": {
                "run_id": run,
                "pr_number": 7,
                "pr_url": "https://github.com/acme/shop/pull/7",
                "pr_branch": "shp-1-cart-keep-the-total-in-step",
            }}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
    }
}

fn text(pull: &Value, field: &str) -> String {
    pull[field]
        .as_str()
        .unwrap_or_else(|| panic!("no {field} in {pull}"))
        .to_string()
}

/// Nothing Hulahoop used to wrap a pull request in.
fn assert_unbranded(title: &str, body: &str) {
    assert!(!title.contains("hulahoop"), "{title}");
    assert!(!body.contains("Opened by Hulahoop"), "{body}");
    assert!(!body.contains("What changed"), "{body}");
}

// --- Done when 1, 2 and 4: the default --------------------------------------------

/// Done when 1: the task's title, byte for byte, with nothing added.
#[tokio::test]
async fn a_pull_request_has_the_tasks_title_with_nothing_added() {
    let f = fixture().await;
    let run = f.turn().await;
    f.hand_over(run, SUMMARY, true).await;
    let pull = f.pull_request().await;
    assert_eq!(text(&pull, "title"), TITLE, "{pull}");
}

/// Done when 4: the run's summary, then the reviewer's verdict; no copy of the
/// task's description, and the spec carries no raw parts left to wrap.
#[tokio::test]
async fn by_default_the_description_is_the_summary_then_the_verdict() {
    let f = fixture().await;
    let run = f.turn().await;
    f.hand_over(run, SUMMARY, true).await;
    f.reviewed(run, VERDICT).await;
    let pull = f.pull_request().await;
    let body = text(&pull, "body");
    assert!(body.starts_with(SUMMARY), "the summary comes first: {body}");
    let verdict = body
        .find(VERDICT)
        .unwrap_or_else(|| panic!("the verdict is in the description: {body}"));
    assert!(verdict > SUMMARY.len(), "the verdict follows: {body}");
    assert!(!body.contains(DESCRIPTION), "no copy of the task: {body}");
    assert!(!body.contains("\n---\n"), "no rule after a copy: {body}");
    assert_unbranded(&text(&pull, "title"), &body);
    assert!(pull["summary"].is_null(), "the body is final: {pull}");
    assert!(pull["review"].is_null(), "the body is final: {pull}");
}

/// A turn with no summary and no review still says something.
#[tokio::test]
async fn a_default_with_no_summary_says_so_and_adds_no_verdict() {
    let f = fixture().await;
    let run = f.turn().await;
    f.hand_over(run, "", true).await;
    let pull = f.pull_request().await;
    let body = text(&pull, "body");
    assert!(
        body.contains("The agent left no summary for this change."),
        "{body}"
    );
    assert!(!body.contains("Reviewer verdict"), "{body}");
    assert!(!body.contains(DESCRIPTION), "{body}");
}

// --- Done when 3 and 7: given text is used exactly -------------------------------

/// Done when 3: an agent that gives a title and a description gets exactly
/// those, with no verdict, note or footer added.
#[tokio::test]
async fn a_given_title_and_description_are_used_exactly() {
    let f = fixture().await;
    let run = f.turn().await;
    let title = "fix(cart): keep the total in step [SHOP-42]";
    let description = "## Why\n\nThe total drifted.\n\n## How\n\n- recompute on every change";
    let recorded = f
        .describe(run, json!({"title": title, "description": description}))
        .await;
    assert_eq!(recorded["recorded"], "pull request", "{recorded}");
    assert_eq!(recorded["title"], title, "{recorded}");
    assert_eq!(recorded["description"], description, "{recorded}");
    f.hand_over(run, SUMMARY, true).await;
    f.reviewed(run, VERDICT).await;
    let pull = f.pull_request().await;
    assert_eq!(text(&pull, "title"), title, "{pull}");
    assert_eq!(text(&pull, "body"), description, "{pull}");
}

/// Done when 7: neither the default description nor a given one says
/// "Opened by Hulahoop".
#[tokio::test]
async fn no_description_says_opened_by_hulahoop() {
    let f = fixture().await;
    let run = f.turn().await;
    f.hand_over(run, SUMMARY, true).await;
    f.reviewed(run, VERDICT).await;
    let (job, spec) = f.claim_open_pr().await.expect("the open_pr job");
    let default = &spec["pull_request"];
    assert!(
        !text(default, "body").contains("Opened by Hulahoop"),
        "{default}"
    );
    // One push at a time: the next one waits until this one is done.
    f.job_done(&job, run).await;

    f.back_in_progress().await;
    let again = f.turn().await;
    f.describe(
        again,
        json!({"description": "Keeps the cart's total right."}),
    )
    .await;
    f.hand_over(again, "Gave the description.", true).await;
    let given = f.pull_request().await;
    assert_eq!(text(&given, "body"), "Keeps the cart's total right.");
    assert!(!text(&given, "body").contains("Opened by Hulahoop"));
}

// --- The tool ----------------------------------------------------------------------

/// Stored trimmed; a second call replaces; an argument not given keeps what
/// the task holds; a title only leaves the description on its default.
#[tokio::test]
async fn the_tool_stores_replaces_and_keeps_what_it_is_not_given() {
    let f = fixture().await;
    let run = f.turn().await;
    f.describe(
        run,
        json!({"title": "  fix: first  ", "description": "\nFirst.\n\n"}),
    )
    .await;
    assert_eq!(
        f.stored().await,
        (Some("fix: first".into()), Some("First.".into()))
    );
    let second = f.describe(run, json!({"title": "fix: second"})).await;
    assert_eq!(second["title"], "fix: second", "{second}");
    assert_eq!(second["description"], "First.", "{second}");
    assert_eq!(
        f.stored().await,
        (Some("fix: second".into()), Some("First.".into()))
    );
    f.describe(run, json!({"description": "Second."})).await;
    assert_eq!(
        f.stored().await,
        (Some("fix: second".into()), Some("Second.".into()))
    );
}

/// Only one of the two given: the other stays on its default.
#[tokio::test]
async fn a_given_title_alone_leaves_the_default_description() {
    let f = fixture().await;
    let run = f.turn().await;
    f.describe(run, json!({"title": "fix: keep the total"}))
        .await;
    f.hand_over(run, SUMMARY, true).await;
    let pull = f.pull_request().await;
    assert_eq!(text(&pull, "title"), "fix: keep the total");
    assert!(text(&pull, "body").starts_with(SUMMARY), "{pull}");
}

/// GitHub's limits are counted in characters, and the last one in is taken.
#[tokio::test]
async fn a_title_of_256_characters_is_taken() {
    let f = fixture().await;
    let run = f.turn().await;
    let title = "é".repeat(256);
    let recorded = f.describe(run, json!({ "title": title })).await;
    assert_eq!(recorded["title"], title.as_str());
    let description = "d".repeat(65536);
    f.describe(run, json!({ "description": description })).await;
    assert_eq!(f.stored().await.1.map(|d| d.len()), Some(65536));
}

/// Every refusal names what is wrong, and none stores anything.
#[tokio::test]
async fn each_refusal_says_why_and_stores_nothing() {
    let f = fixture().await;
    let run = f.turn().await;

    let refusal = f.refused(run, json!({})).await;
    assert!(
        refusal.contains("a title, a description, or both"),
        "{refusal}"
    );
    let refusal = f.refused(run, json!({"title": "a".repeat(257)})).await;
    assert!(
        refusal.contains("256") && refusal.contains("257"),
        "names the limit and the size: {refusal}"
    );
    let refusal = f.refused(run, json!({"title": "fix: two\nlines"})).await;
    assert!(refusal.contains("line"), "{refusal}");
    let refusal = f.refused(run, json!({"title": "   "})).await;
    assert!(refusal.contains("empty"), "{refusal}");
    let refusal = f.refused(run, json!({"description": " \n "})).await;
    assert!(refusal.contains("empty"), "{refusal}");
    let refusal = f
        .refused(run, json!({"description": "d".repeat(65537)}))
        .await;
    assert!(
        refusal.contains("65536") && refusal.contains("65537"),
        "names the limit and the size: {refusal}"
    );
    // A good title beside a bad description is refused whole.
    let refusal = f
        .refused(
            run,
            json!({"title": "fix: fine", "description": "d".repeat(65537)}),
        )
        .await;
    assert!(refusal.contains("65536"), "{refusal}");
    assert_eq!(f.stored().await, (None, None));
}

#[tokio::test]
async fn a_task_with_no_repository_has_no_pull_request_to_describe() {
    let f = fixture().await;
    let run = f.turn().await;
    sqlx::query("update issues set repo_id = null where id = ?")
        .bind(f.task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let refusal = f.refused(run, json!({"title": "fix: x"})).await;
    assert!(refusal.contains("no repository"), "{refusal}");
    assert_eq!(f.stored().await, (None, None));
}

// --- Done when 5: a later turn updates the open pull request ---------------------

/// Without new text and without a new head, handing over again pushes
/// nothing: the pull request already says what it should.
#[tokio::test]
async fn a_later_turn_that_gives_nothing_queues_no_push() {
    let f = fixture().await;
    let first = f.turn().await;
    f.hand_over(first, SUMMARY, true).await;
    f.pull_request_open_with(first).await;
    f.back_in_progress().await;
    let again = f.turn().await;
    f.hand_over(again, "Nothing to change.", false).await;
    assert_eq!(f.queued_open_prs().await, 0);
}

/// Done when 5: a second turn that gives a new title updates the open pull
/// request, though the head is the one already pushed; once that push is
/// done, nothing is queued again.
#[tokio::test]
async fn a_second_turn_that_gives_a_new_title_updates_the_open_pull_request() {
    let f = fixture().await;
    let first = f.turn().await;
    f.hand_over(first, SUMMARY, true).await;
    f.pull_request_open_with(first).await;

    f.back_in_progress().await;
    let again = f.turn().await;
    f.describe(again, json!({"title": "fix(cart): keep the total in step"}))
        .await;
    f.hand_over(again, "Renamed the pull request.", false).await;
    assert_eq!(f.queued_open_prs().await, 1, "one push for the new title");
    let (job, spec) = f.claim_open_pr().await.expect("the open_pr job");
    let pull = &spec["pull_request"];
    assert_eq!(text(pull, "title"), "fix(cart): keep the total in step");
    assert_eq!(pull["number"], 7, "the same pull request: {pull}");

    f.job_done(&job, first).await;
    assert_eq!(f.queued_open_prs().await, 0, "no second push: {pull}");
}

// --- Done when 6: a skill sets the convention --------------------------------------

/// Done when 6: a skill that says titles start with `fix:` reaches the agent;
/// the agent (scripted here, no model) follows it through the tool; the pull
/// request's title starts with `fix:`.
#[tokio::test]
async fn a_skill_that_says_titles_start_with_fix_gives_a_fix_title() {
    let f = fixture().await;
    let skills = SkillService::new(&f.engine.db);
    let skill = skills
        .create(
            f.workspace,
            "pull-requests",
            "How this team writes pull requests.",
            "Pull request titles start with `fix:`.",
        )
        .await
        .unwrap();
    skills
        .set_for_agent(f.developer, &[skill.id])
        .await
        .unwrap();

    let run = f.turn().await;
    let spec = f.spec(run).await;
    let body = spec["skills"]
        .as_array()
        .unwrap_or_else(|| panic!("the spec carries skills: {spec}"))
        .iter()
        .find(|s| s["name"] == "pull-requests")
        .unwrap_or_else(|| panic!("the agent is given the skill: {spec}"))["body"]
        .as_str()
        .unwrap()
        .to_string();
    let prefix = body
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("the skill names a prefix: {body}"));
    f.describe(run, json!({ "title": format!("{prefix} {TITLE}") }))
        .await;
    f.hand_over(run, SUMMARY, true).await;

    let pull = f.pull_request().await;
    let title = text(&pull, "title");
    assert!(title.starts_with("fix:"), "{title}");
    assert_eq!(title, format!("fix: {TITLE}"));
}
