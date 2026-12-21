//! Acceptance tests for the MCP server (`POST /mcp`).
//!
//! The contract these tests fix (see the task's plan and `docs/MCP.md`):
//! - JSON-RPC 2.0 over HTTP POST, one object in, one JSON response out, no session.
//! - A run token is handed to a run in its spec (`GET /internal/runs/{id}/spec`,
//!   field `mcp_token`), works only for that run's task, and dies with the run.
//! - Any credential `Authenticator::resolve` accepts is a person, with that
//!   person's workspace membership.
//! - Turn-result tools only record; the run's completion applies them. They
//!   are the only source of a turn's result: nothing is read out of the
//!   closing message, and a turn that records nothing waits for a person.
//! - Every `tools/call` leaves one `mcp_calls` row.

use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::{IssueService, RepoService, RunService};
use hulahoop_server::skills::{CONTRACT, TOOLS_SKILL};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration as StdDuration;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::time;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-tests";

/// In progress belongs to the Developer and the Reviewer; a review that asks
/// for changes sends it back, an approval sends it to review.
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// A change to either list breaks the contract `docs/MCP.md` publishes and the
/// settings in `hulahoop-extensions` depend on: tools may be added, never
/// renamed or removed.
const RUN_TOOLS: [&str; 22] = [
    "ask_for_build_room",
    "ask_for_folder",
    "ask_question",
    "check_item",
    "describe_pull_request",
    "list_artifacts",
    "list_releases",
    "name_branch",
    "name_commit",
    "preview_release",
    "propose_split",
    "propose_task",
    "read_artifact",
    "read_checklist",
    "read_comments",
    "read_pull_request",
    "read_task",
    "record_repository",
    "record_verdict",
    "return_task",
    "save_note",
    "search_notes",
];
const PERSON_TOOLS: [&str; 66] = [
    "abandon_task",
    "accept_proposal",
    "accept_split",
    "add_after",
    "answer_lumi",
    "answer_question",
    "archive_note",
    "ask_person",
    "cancel_run",
    "comment",
    "comment_and_resume",
    "create_routine",
    "create_sub_task",
    "create_task",
    "delete_release",
    "delete_routine",
    "detach_sub_task",
    "dismiss_proposal",
    "draft_release",
    "forget_note",
    "link_sub_task",
    "list_agents",
    "list_artifacts",
    "list_milestones",
    "list_notes",
    "list_projects",
    "list_proposals",
    "list_releases",
    "list_routines",
    "list_runs",
    "list_tasks",
    "mark_task",
    "move_task",
    "pass_turn",
    "plan_again",
    "preview_release",
    "read_agent_activity",
    "read_artifact",
    "read_checklist",
    "read_comments",
    "read_costs",
    "read_effort",
    "read_release",
    "read_routine",
    "read_run",
    "read_split",
    "read_task",
    "reject_split",
    "remove_after",
    "reorder_sub_tasks",
    "rerun_failed_checks",
    "retry_run",
    "run_routine",
    "save_note",
    "set_assignee",
    "set_milestone",
    "set_priority",
    "set_time_zone",
    "start_routine",
    "stop_routine",
    "update_branch",
    "update_release",
    "update_routine",
    "update_task",
    "updates",
    "write_release_notes",
];

struct Fixture {
    base: String,
    workspace: Uuid,
    owner: Uuid,
    /// TSK-1: in progress, a finished Developer run behind it.
    task: Uuid,
    /// TSK-2: another task in the same workspace.
    other: Uuid,
    /// The Reviewer's run on TSK-1, queued (so live).
    run: Uuid,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-mcp-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner: Uuid = sqlx::query_scalar("select user_id from workspace_members limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let (developer, reviewer) = (Uuid::now_v7(), Uuid::now_v7());
    let then = Utc::now() - Duration::seconds(30);
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
    }
    let mut tasks = Vec::new();
    for number in [1, 2] {
        let id = Uuid::now_v7();
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,null,null,?,?,?,'The body.','in_progress',?,?)")
            .bind(id).bind(workspace).bind(format!("TSK-{number}")).bind(number)
            .bind(format!("Task {number}")).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        tasks.push(id);
    }
    // The Developer's finished turn is what the Reviewer judges.
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, summary, created_at, finished_at) values (?,?,null,?,1,'main','prompt',?,'succeeded','model-x','Built it.',?,?)")
        .bind(Uuid::now_v7()).bind(tasks[0]).bind(developer)
        .bind(dir.join("runs/dev").to_string_lossy().to_string()).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    let run = engine
        .start_run(tasks[0], Some(reviewer), None)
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
        workspace,
        owner,
        task: tasks[0],
        other: tasks[1],
        run,
        engine,
        http: reqwest::Client::new(),
        dir,
    }
}

impl Fixture {
    /// The run token as the runner is handed it: in the run's spec.
    async fn run_token(&self, run: Uuid) -> String {
        let res = self
            .http
            .get(format!("{}/internal/runs/{run}/spec", self.base))
            .bearer_auth(SERVER_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let spec: Value = res.json().await.unwrap();
        spec["mcp_token"]
            .as_str()
            .unwrap_or_else(|| panic!("the spec carries no mcp_token: {spec}"))
            .to_string()
    }

    /// A personal API token for the workspace's owner.
    async fn person_token(&self) -> String {
        auth::create_api_token(&self.engine.db, self.owner, "mcp")
            .await
            .unwrap()
            .1
    }

    async fn raw(&self, bearer: Option<&str>, body: &str, origin: Option<&str>) -> (u16, Value) {
        let mut req = self
            .http
            .post(format!("{}/mcp", self.base))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(body.to_string());
        if let Some(t) = bearer {
            req = req.bearer_auth(t);
        }
        if let Some(o) = origin {
            req = req.header("origin", o);
        }
        let res = req.send().await.unwrap();
        let status = res.status().as_u16();
        let text = res.text().await.unwrap_or_default();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// One JSON-RPC request; the HTTP status and the whole response object.
    async fn rpc(&self, bearer: &str, method: &str, params: Value) -> (u16, Value) {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.raw(Some(bearer), &body.to_string(), None).await
    }

    /// `tools/call`; the JSON-RPC `result` or `error` object, whichever came.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let (status, body) = self
            .rpc(
                bearer,
                "tools/call",
                json!({"name": tool, "arguments": arguments}),
            )
            .await;
        assert_eq!(status, 200, "{tool}: {body}");
        if body["error"].is_object() {
            return json!({"rpc_error": body["error"]});
        }
        body["result"].clone()
    }

    /// A call that has to succeed; the JSON in its text block.
    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        let result = self.call(bearer, tool, arguments.clone()).await;
        assert_eq!(result["isError"], false, "{tool} {arguments}: {result}");
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool}: no text block: {result}"));
        assert_eq!(result["content"][0]["type"], "text");
        serde_json::from_str(text).unwrap_or_else(|_| panic!("{tool}: text is not JSON: {text}"))
    }

    /// A call the tool refuses: `isError: true` with a sentence, or a JSON-RPC error.
    async fn refused(&self, bearer: &str, tool: &str, arguments: Value) -> String {
        let result = self.call(bearer, tool, arguments.clone()).await;
        if result["rpc_error"].is_object() {
            return result["rpc_error"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        }
        assert_eq!(
            result["isError"], true,
            "{tool} {arguments} should be refused: {result}"
        );
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    async fn tool_names(&self, bearer: &str) -> Vec<String> {
        let (status, body) = self.rpc(bearer, "tools/list", json!({})).await;
        assert_eq!(status, 200, "{body}");
        let mut names: Vec<String> = body["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools: {body}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    /// What the runner posts when the agent's turn ends.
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

    async fn status(&self, task: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .status
    }

    async fn review(&self, run: Uuid) -> Option<(String, String)> {
        sqlx::query_as("select verdict, body from reviews where reviewer_run_id = ?")
            .bind(run)
            .fetch_optional(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn pinned(&self, task: Uuid) -> Option<String> {
        let issue = IssueService::new(&self.engine.db).get(task).await.unwrap();
        let id = issue.pinned_comment_id?;
        sqlx::query_scalar("select body from comments where id = ?")
            .bind(id)
            .fetch_optional(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn count(&self, sql: &'static str, id: Uuid) -> i64 {
        sqlx::query_scalar(sql)
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }
}

fn finished(body: &str, verdict: Option<&str>) -> Value {
    json!({"status": "succeeded", "body": body, "verdict": verdict})
}

// --- Protocol ---------------------------------------------------------------

#[tokio::test]
async fn the_endpoint_speaks_json_rpc_over_post() {
    let f = fixture().await;
    let token = f.person_token().await;

    let (status, init) = f
        .rpc(
            &token,
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
        )
        .await;
    assert_eq!(status, 200, "{init}");
    assert_eq!(init["jsonrpc"], "2.0");
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "hulahoop");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    let (_, older) = f
        .rpc(
            &token,
            "initialize",
            json!({"protocolVersion": "2025-03-26"}),
        )
        .await;
    assert_eq!(older["result"]["protocolVersion"], "2025-03-26");
    let (_, unknown) = f
        .rpc(
            &token,
            "initialize",
            json!({"protocolVersion": "1999-01-01"}),
        )
        .await;
    assert_eq!(unknown["result"]["protocolVersion"], "2025-06-18");

    let (_, ping) = f.rpc(&token, "ping", json!({})).await;
    assert_eq!(ping["result"], json!({}));

    // A notification has no id and gets no answer.
    let (status, _) = f
        .raw(
            Some(&token),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            None,
        )
        .await;
    assert_eq!(status, 202);

    let (_, missing) = f.rpc(&token, "resources/list", json!({})).await;
    assert_eq!(missing["error"]["code"], -32601, "{missing}");

    let (status, garbled) = f.raw(Some(&token), "{not json", None).await;
    assert_eq!(status, 400);
    assert_eq!(garbled["error"]["code"], -32700, "{garbled}");

    let (_, batch) = f
        .raw(
            Some(&token),
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
            None,
        )
        .await;
    assert_eq!(batch["error"]["code"], -32600, "{batch}");

    // Stateless: no stream to open, no session to end.
    for method in [reqwest::Method::GET, reqwest::Method::DELETE] {
        let res = f
            .http
            .request(method, format!("{}/mcp", f.base))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 405);
    }

    // Every tool's schema is a closed object.
    let (_, list) = f.rpc(&token, "tools/list", json!({})).await;
    for tool in list["result"]["tools"].as_array().unwrap() {
        assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{tool}");
    }

    // A tool the caller does not have, or arguments that fail its schema.
    let bad_name = f
        .call(&token, "record_verdict", json!({"verdict": "done"}))
        .await;
    assert_eq!(bad_name["rpc_error"]["code"], -32602, "{bad_name}");
    let bad_args = f.call(&token, "list_tasks", json!({"colour": "red"})).await;
    assert_eq!(bad_args["rpc_error"]["code"], -32602, "{bad_args}");
    let missing_required = f.call(&token, "create_task", json!({})).await;
    assert_eq!(missing_required["rpc_error"]["code"], -32602);
}

#[tokio::test]
async fn a_request_without_a_valid_token_is_401_and_a_browser_origin_is_403() {
    let f = fixture().await;
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    for bearer in [None, Some("garbage"), Some("hrt_nonsense")] {
        let (status, _) = f.raw(bearer, ping, None).await;
        assert_eq!(status, 401, "{bearer:?}");
    }
    // A run token whose signature was not made by this server.
    let forged = format!("hrt_{}_{}", f.run.simple(), "0".repeat(64));
    assert_eq!(f.raw(Some(&forged), ping, None).await.0, 401);
    let res = f
        .http
        .post(format!("{}/mcp", f.base))
        .body(ping)
        .send()
        .await
        .unwrap();
    assert!(res.headers().contains_key("www-authenticate"));

    let token = f.person_token().await;
    let (status, _) = f
        .raw(Some(&token), ping, Some("https://evil.example"))
        .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn the_tool_names_are_pinned() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    let person = f.person_token().await;
    assert_eq!(f.tool_names(&run).await, RUN_TOOLS);
    assert_eq!(f.tool_names(&person).await, PERSON_TOOLS);
    // The server token is a person too: the local owner.
    assert_eq!(f.tool_names(SERVER_TOKEN).await, PERSON_TOOLS);
}

/// Sub-tasks and `after` links are a person's to make: a run can read them in
/// `read_task` and change none of them.
#[tokio::test]
async fn a_run_cannot_reach_the_sub_task_tools() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    for tool in [
        "create_sub_task",
        "link_sub_task",
        "detach_sub_task",
        "reorder_sub_tasks",
        "add_after",
        "remove_after",
    ] {
        assert!(PERSON_TOOLS.contains(&tool), "{tool} is a person tool");
        let refusal = f
            .refused(&run, tool, json!({"task": "TSK-2", "after": "TSK-1"}))
            .await;
        assert_eq!(
            refusal,
            format!("there is no tool named {tool:?} for this token")
        );
    }
}

/// Ready marker, Done when 6: marking a task is a person's, so a run token
/// neither lists `mark_task` nor calls it. The person's list is checked too,
/// so the refusal cannot pass before the tool exists.
#[tokio::test]
async fn a_run_neither_lists_nor_calls_mark_task() {
    let f = fixture().await;
    let person = f.person_token().await;
    assert!(
        f.tool_names(&person)
            .await
            .contains(&"mark_task".to_string()),
        "a person is offered mark_task"
    );
    let run = f.run_token(f.run).await;
    assert!(!f.tool_names(&run).await.contains(&"mark_task".to_string()));
    sqlx::query("update issues set status = 'backlog' where id = ?")
        .bind(f.other)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let refusal = f
        .refused(&run, "mark_task", json!({"task": "TSK-2", "as": "ready"}))
        .await;
    assert_eq!(
        refusal,
        "there is no tool named \"mark_task\" for this token"
    );
    let ready: bool = sqlx::query_scalar("select ready from issues where id = ?")
        .bind(f.other)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert!(!ready, "the task stays Unplanned");
}

#[tokio::test]
async fn the_spec_hands_the_run_its_token_and_input_json_never_does() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    assert!(token.starts_with("hrt_"), "{token}");
    assert_eq!(
        f.run_token(f.run).await,
        token,
        "a re-read gives the same token"
    );
    let run = RunService::new(&f.engine.db).get(f.run).await.unwrap();
    let input = fs::read_to_string(Path::new(&run.artifact_dir).join("input.json")).unwrap();
    assert!(!input.contains(&token));
}

// --- Run token: turn results ------------------------------------------------

#[tokio::test]
async fn a_recorded_verdict_moves_the_task() {
    let tool = fixture().await;
    let token = tool.run_token(tool.run).await;
    let recorded = tool
        .ok(&token, "record_verdict", json!({"verdict": "approved"}))
        .await;
    assert_eq!(recorded["recorded"], "verdict");
    assert_eq!(recorded["verdict"], "approved");
    // Recording does not act: the task is where it was until the turn ends.
    assert_eq!(tool.status(tool.task).await, "in_progress");
    tool.complete(tool.run, finished("Looks right.", None))
        .await;

    let status = tool.status(tool.task).await;
    assert!(
        status != "in_progress" && status != "blocked",
        "an approval moves the task on: {status}"
    );
    assert_eq!(
        tool.review(tool.run).await,
        Some(("approved".into(), "Looks right.".into()))
    );
}

/// The text of the note a turn that recorded no result leaves on its task.
fn waiting_note(again: bool) -> String {
    format!(
        "Reviewer ended its turn without recording a verdict or a question{}. Its closing message is Reviewer's last message. Answer here to give it another turn with your answer, or move the task yourself.",
        if again { ", and did not when asked once more" } else { "" }
    )
}

/// The cutover after which a completion's own `verdict` and `question` are
/// ignored; runs created before it were started by an old runner.
async fn set_cutover(f: &Fixture, at: chrono::DateTime<Utc>) {
    sqlx::query("insert or replace into meta (key, value) values ('marker_cutover_at', ?)")
        .bind(at.to_rfc3339())
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
}

/// HUL-77: a closing message that names a verdict in a sentence changes
/// nothing. Neither does a `verdict` field a new runner never sends: with no
/// recorded result the task waits for a person exactly as it would for the
/// same message without the sentence.
#[tokio::test]
async fn a_closing_message_that_names_a_verdict_changes_nothing() {
    let named = fixture().await;
    set_cutover(&named, Utc::now() - Duration::hours(1)).await;
    let body = "Read the change. I would normally write HULAHOOP_VERDICT: pass here.";
    named
        .complete(named.run, finished(body, Some("approved")))
        .await;

    let plain = fixture().await;
    set_cutover(&plain, Utc::now() - Duration::hours(1)).await;
    plain
        .complete(plain.run, finished("Read the change.", None))
        .await;

    assert!(
        named.review(named.run).await.is_none(),
        "no review was read"
    );
    assert_eq!(named.status(named.task).await, "blocked");
    assert_eq!(
        named.status(named.task).await,
        plain.status(plain.task).await
    );
    assert_eq!(
        RunService::new(&named.engine.db)
            .get(named.run)
            .await
            .unwrap()
            .status,
        "succeeded"
    );
    assert_eq!(named.pinned(named.task).await, Some(waiting_note(false)));
    assert_eq!(
        named.pinned(named.task).await,
        plain.pinned(plain.task).await
    );
}

/// A turn that recorded no verdict and no question, even after the runner
/// asked once more, is not guessed at: the run stands, its closing message is
/// shown, and the task waits for a person with a pinned note saying why.
#[tokio::test]
async fn a_turn_with_no_recorded_result_waits_for_a_person() {
    let f = fixture().await;
    f.complete(
        f.run,
        json!({"status": "succeeded", "body": "Blocking: the date.", "reminded": true}),
    )
    .await;
    assert!(f.review(f.run).await.is_none());
    assert_eq!(f.status(f.task).await, "blocked");
    assert_eq!(
        RunService::new(&f.engine.db)
            .get(f.run)
            .await
            .unwrap()
            .status,
        "succeeded"
    );
    assert_eq!(f.pinned(f.task).await, Some(waiting_note(true)));
    let shown = f
        .count(
            "select count(*) from comments where issue_id = ? and author_type = 'agent' and body = 'Blocking: the date.'",
            f.task,
        )
        .await;
    assert_eq!(shown, 1, "the closing message is on the task");
    assert_eq!(
        f.count(
            "select count(*) from run_turn_results where run_id = ?",
            f.run
        )
        .await,
        0
    );

    // Not reminded (an old runner, or a lookup that failed): the same wait,
    // without saying it was asked again.
    let g = fixture().await;
    g.complete(g.run, finished("Blocking: the date.", None))
        .await;
    assert_eq!(g.status(g.task).await, "blocked");
    assert_eq!(g.pinned(g.task).await, Some(waiting_note(false)));
}

/// During the upgrade, a run an old runner started may still end with the
/// verdict that runner read from its closing message. A run created before
/// the cutover is read that one last time.
#[tokio::test]
async fn an_old_runners_verdict_is_honoured_for_a_run_created_before_the_cutover() {
    let f = fixture().await;
    set_cutover(&f, Utc::now() + Duration::hours(1)).await;
    f.complete(
        f.run,
        finished("Blocking: the date.", Some("changes_requested")),
    )
    .await;
    assert_eq!(
        f.review(f.run).await,
        Some(("changes_requested".into(), "Blocking: the date.".into()))
    );

    // A recorded result still comes first.
    let g = fixture().await;
    set_cutover(&g, Utc::now() + Duration::hours(1)).await;
    let token = g.run_token(g.run).await;
    g.ok(&token, "record_verdict", json!({"verdict": "approved"}))
        .await;
    g.complete(g.run, finished("Fine.", Some("changes_requested")))
        .await;
    assert_eq!(g.review(g.run).await.unwrap().0, "approved");
}

/// A closing message is never a source of notes: only `save_note` saves one.
#[tokio::test]
async fn a_closing_message_saves_no_note() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    f.ok(&token, "record_verdict", json!({"verdict": "approved"}))
        .await;
    f.complete(
        f.run,
        finished(
            "Fine.\nHULAHOOP_MEMORY: workspace gotcha envrc is blocked — run commands via direnv exec",
            None,
        ),
    )
    .await;
    let notes: i64 = sqlx::query_scalar("select count(*) from memories where workspace_id = ?")
        .bind(f.workspace)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(notes, 0);
}

#[tokio::test]
async fn an_asked_question_blocks_the_task_when_the_turn_ends() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let asked = f
        .ok(
            &token,
            "ask_question",
            json!({"question": "Argon2id or PBKDF2?"}),
        )
        .await;
    assert_eq!(asked["recorded"], "question");
    assert_eq!(f.status(f.task).await, "in_progress");
    f.complete(f.run, finished("Need a decision.", None)).await;
    assert_eq!(f.status(f.task).await, "blocked");
    assert_eq!(
        f.pinned(f.task).await.as_deref(),
        Some("Argon2id or PBKDF2?")
    );
    // A question that is only blanks is refused.
    let other = fixture().await;
    let token = other.run_token(other.run).await;
    other
        .refused(&token, "ask_question", json!({"question": "   "}))
        .await;
}

#[tokio::test]
async fn the_last_of_verdict_and_question_wins() {
    // Question, then verdict: the verdict stands and nothing blocks.
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    f.ok(&token, "ask_question", json!({"question": "Which one?"}))
        .await;
    f.ok(&token, "record_verdict", json!({"verdict": "approved"}))
        .await;
    f.complete(f.run, finished("Fine.", None)).await;
    assert_ne!(f.status(f.task).await, "blocked");
    assert_eq!(f.review(f.run).await.unwrap().0, "approved");

    // Verdict, then question: the task blocks on the question.
    let g = fixture().await;
    let token = g.run_token(g.run).await;
    g.ok(&token, "record_verdict", json!({"verdict": "approved"}))
        .await;
    g.ok(&token, "ask_question", json!({"question": "Which one?"}))
        .await;
    g.complete(g.run, finished("Fine.", None)).await;
    assert_eq!(g.status(g.task).await, "blocked");
    assert_eq!(g.pinned(g.task).await.as_deref(), Some("Which one?"));
    assert!(g.review(g.run).await.is_none());
}

/// `return_task` checks its reason before anything else, answers what it
/// recorded, and warns when this pair has returned the task once already.
#[tokio::test]
async fn a_return_is_recorded_with_its_target_and_warned_about_the_second_time() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let blank = f
        .refused(
            &token,
            "return_task",
            json!({"to": "Developer", "reason": "  "}),
        )
        .await;
    assert!(blank.contains("a return needs a reason"), "{blank}");
    let long = f
        .refused(
            &token,
            "return_task",
            json!({"to": "Developer", "reason": "x".repeat(4097)}),
        )
        .await;
    assert!(long.contains("a reason is at most 4096 bytes"), "{long}");
    assert!(RunService::new(&f.engine.db)
        .turn_result(f.run)
        .await
        .unwrap()
        .is_none());

    let recorded = f
        .ok(
            &token,
            "return_task",
            json!({"to": "@developer", "reason": "The build misses the export."}),
        )
        .await;
    assert_eq!(
        recorded,
        json!({"recorded": "return", "to": "Developer", "takes_effect": "when the turn ends"})
    );

    let mut ids = Vec::new();
    for name in ["Reviewer", "Developer"] {
        let id: Uuid = sqlx::query_scalar("select id from agents where name = ?")
            .bind(name)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
        ids.push(id);
    }
    let pair = format!("{}>{}", ids[0], ids[1]);
    sqlx::query("update issues set turn_returns = ? where id = ?")
        .bind(json!([pair]).to_string())
        .bind(f.task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let again = f
        .ok(
            &token,
            "return_task",
            json!({"to": "Developer", "reason": "Still missing."}),
        )
        .await;
    assert_eq!(again["recorded"], "return");
    assert_eq!(
        again["warning"],
        "You have already returned this task to Developer in In progress. A second return is not carried out: the task goes to a person, with your reason as the question."
    );
}

#[tokio::test]
async fn a_named_commit_reaches_the_runner() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let turn_result = || async {
        let res = f
            .http
            .get(format!("{}/internal/runs/{}/turn-result", f.base, f.run))
            .bearer_auth(SERVER_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        res.json::<Value>().await.unwrap()
    };
    let nothing = turn_result().await;
    assert!(nothing["commit_title"].is_null(), "{nothing}");
    assert!(nothing["verdict"].is_null() && nothing["question"].is_null());

    let named = f
        .ok(
            &token,
            "name_commit",
            json!({"title": "`Add the MCP endpoint`"}),
        )
        .await;
    assert_eq!(named["recorded"], "commit");
    assert_eq!(named["title"], "Add the MCP endpoint");
    f.ok(&token, "record_verdict", json!({"verdict": "done"}))
        .await;
    let stored = turn_result().await;
    assert_eq!(stored["commit_title"], "Add the MCP endpoint");
    assert_eq!(stored["verdict"], "done");
    f.refused(&token, "name_commit", json!({"title": " `` "}))
        .await;
    // The runner's route is the runner's: a run token cannot read it.
    let res = f
        .http
        .get(format!("{}/internal/runs/{}/turn-result", f.base, f.run))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
}

// --- Run token: memory ------------------------------------------------------

#[tokio::test]
async fn a_saved_note_is_stored() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let saved = f
        .ok(
            &token,
            "save_note",
            json!({"scope": "workspace", "kind": "gotcha", "title": "The mirror needs jj", "body": "Install jj before the first run."}),
        )
        .await;
    assert_eq!(saved["saved"], "added", "{saved}");
    let row: (
        String,
        String,
        String,
        String,
        String,
        Option<Uuid>,
        Option<Uuid>,
        String,
    ) = sqlx::query_as(
        "select scope, scope_ref, kind, title, body, source_issue_id, source_run_id, author
               from memories where workspace_id = ? and title = 'The mirror needs jj'",
    )
    .bind(f.workspace)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(
        row,
        (
            "workspace".into(),
            String::new(),
            "gotcha".into(),
            "The mirror needs jj".into(),
            "Install jj before the first run.".into(),
            Some(f.task),
            Some(f.run),
            "Reviewer".into(),
        )
    );
    // `agent` with no name is the run's own agent.
    f.ok(
        &token,
        "save_note",
        json!({"scope": "agent", "kind": "preference", "title": "Short reviews", "body": "Keep every review under a page."}),
    )
    .await;
    let agent_ref: String =
        sqlx::query_scalar("select scope_ref from memories where title = 'Short reviews'")
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(agent_ref, "Reviewer");

    let found = f
        .ok(&token, "search_notes", json!({"query": "mirror"}))
        .await;
    let titles: Vec<&str> = found["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["The mirror needs jj"]);

    // A kind outside the list is refused, and saves nothing.
    f.refused(
        &token,
        "save_note",
        json!({"scope": "workspace", "kind": "rumour", "title": "x", "body": "y"}),
    )
    .await;
    // Three saves per run; the fourth is refused.
    f.ok(
        &token,
        "save_note",
        json!({"scope": "workspace", "kind": "fact", "title": "Ports are random", "body": "The server picks a free port at start."}),
    )
    .await;
    f.refused(
        &token,
        "save_note",
        json!({"scope": "workspace", "kind": "decision", "title": "Squash merges only", "body": "Main lands each pull request as one commit."}),
    )
    .await;
    let kept: i64 = sqlx::query_scalar("select count(*) from memories where workspace_id = ?")
        .bind(f.workspace)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(kept, 3);
}

// --- Run token: repository notes --------------------------------------------

/// A project with repositories `alpha` and `beta`, and the Developer's live
/// run on a task in `alpha`: (alpha, beta, run).
async fn repository_run(f: &Fixture) -> (Uuid, Uuid, Uuid) {
    let (project, alpha, beta, issue, run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let then = Utc::now() - Duration::seconds(20);
    let pool = &f.engine.db.pool;
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,'Two',?)")
        .bind(project)
        .bind(f.workspace)
        .bind(then)
        .execute(pool)
        .await
        .unwrap();
    for (id, name) in [(alpha, "alpha"), (beta, "beta")] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?,?,'/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(id).bind(project).bind(name).bind(then).execute(pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,?,'TWO-1',1,'In alpha','The body.','in_progress',?,?)")
        .bind(issue).bind(f.workspace).bind(project).bind(alpha).bind(then).bind(then)
        .execute(pool).await.unwrap();
    let developer: Uuid = sqlx::query_scalar("select id from agents where name = 'Developer'")
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt',?,'running','opencode-go/model-x',?)")
        .bind(run).bind(issue).bind(alpha).bind(developer)
        .bind(f.dir.join("runs/alpha").to_string_lossy().to_string()).bind(then)
        .execute(pool).await.unwrap();
    (alpha, beta, run)
}

#[tokio::test]
async fn a_repository_note_belongs_to_the_runs_repository() {
    let f = fixture().await;
    let (alpha, _, run) = repository_run(&f).await;
    let token = f.run_token(run).await;
    let saved = f
        .ok(
            &token,
            "save_note",
            json!({"scope": "repository", "kind": "gotcha", "title": "alpha needs a socket", "body": "Start the daemon first."}),
        )
        .await;
    assert_eq!(saved["saved"], "added", "{saved}");
    let scope: (String, String) = sqlx::query_as(
        "select scope, scope_ref from memories where title = 'alpha needs a socket'",
    )
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(scope, ("repository".into(), alpha.to_string()));

    let none = f.run_token(f.run).await;
    let refused = f
        .refused(
            &none,
            "save_note",
            json!({"scope": "repository", "kind": "fact", "title": "t", "body": "b"}),
        )
        .await;
    assert!(refused.contains("this run has no repository"), "{refused}");
}

// --- Run token: tool folders ------------------------------------------------

/// `alpha` records the `host` environment, as its owner set it, and the
/// Developer has passed preflight there, so an answer can start its turn.
async fn host_repository_run(f: &Fixture) -> (Uuid, Uuid) {
    let (alpha, _, run) = repository_run(f).await;
    let pool = &f.engine.db.pool;
    sqlx::query("update repos set environment = 'host' where id = ?")
        .bind(alpha)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) select agent_id, ?, 1, '', ? from runs where id = ?")
        .bind(alpha)
        .bind(Utc::now())
        .bind(run)
        .execute(pool)
        .await
        .unwrap();
    (alpha, run)
}

/// The task a run works on.
async fn task_of(f: &Fixture, run: Uuid) -> Uuid {
    sqlx::query_scalar("select issue_id from runs where id = ?")
        .bind(run)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap()
}

/// Done when 3, the server's half: a folder a run asks for reaches no run
/// until a person decides it, and the task waits in the Inbox naming it.
#[tokio::test]
async fn asking_for_a_folder_blocks_the_task_on_a_question_naming_it() {
    let f = fixture().await;
    let (alpha, run) = host_repository_run(&f).await;
    let task = task_of(&f, run).await;
    let token = f.run_token(run).await;
    let asked = f
        .ok(
            &token,
            "ask_for_folder",
            json!({"path": "/home/u/.local/go", "why": "the setup command runs go", "on_path": "bin"}),
        )
        .await;
    assert_eq!(asked["recorded"], "question", "{asked}");
    assert_eq!(asked["folder"]["path"], "/home/u/.local/go", "{asked}");
    assert_eq!(asked["folder"]["state"], "pending", "{asked}");
    assert_eq!(asked["takes_effect"], "when the turn ends", "{asked}");
    let folders = RepoService::new(&f.engine.db)
        .tool_folders(alpha)
        .await
        .unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].state.to_string(), "pending");

    f.complete(run, finished("Need a folder.", None)).await;
    assert_eq!(f.status(task).await, "blocked");
    let pinned = f.pinned(task).await.expect("a pinned question");
    assert!(pinned.contains("`alpha`"), "{pinned}");
    assert!(pinned.contains("`/home/u/.local/go`"), "{pinned}");
    assert!(pinned.contains("the setup command runs go"), "{pinned}");
    assert!(pinned.contains("`bin`"), "{pinned}");
}

#[tokio::test]
async fn a_second_ask_for_the_same_folder_writes_no_second_question() {
    let f = fixture().await;
    let (alpha, run) = host_repository_run(&f).await;
    let token = f.run_token(run).await;
    let arguments = json!({"path": "/opt/go", "why": "go", "on_path": "bin"});
    f.ok(&token, "ask_for_folder", arguments.clone()).await;
    let questions =
        "select count(*) from run_turn_results where run_id = ? and question is not null";
    assert_eq!(f.count(questions, run).await, 1);
    let first: String =
        sqlx::query_scalar("select question from run_turn_results where run_id = ?")
            .bind(run)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();

    let again = f.ok(&token, "ask_for_folder", arguments).await;
    assert_eq!(again["folder"]["state"], "pending", "{again}");
    assert!(
        again["recorded"].is_null(),
        "nothing is recorded again: {again}"
    );
    let still: String =
        sqlx::query_scalar("select question from run_turn_results where run_id = ?")
            .bind(run)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(still, first);
    assert_eq!(
        RepoService::new(&f.engine.db)
            .tool_folders(alpha)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_folder_is_refused_where_the_environment_takes_none() {
    let f = fixture().await;
    let none = f.run_token(f.run).await;
    let refused = f
        .refused(
            &none,
            "ask_for_folder",
            json!({"path": "/opt/go", "why": "go"}),
        )
        .await;
    assert!(refused.contains("no repository"), "{refused}");

    let (alpha, _, run) = repository_run(&f).await;
    sqlx::query("update repos set environment = 'flake' where id = ?")
        .bind(alpha)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let token = f.run_token(run).await;
    f.refused(
        &token,
        "ask_for_folder",
        json!({"path": "/opt/go", "why": "go"}),
    )
    .await;
    assert!(RepoService::new(&f.engine.db)
        .tool_folders(alpha)
        .await
        .unwrap()
        .is_empty());
}

/// Deciding the last folder a run asked for resumes the task, and the next
/// run is told what was decided.
#[tokio::test]
async fn deciding_a_folder_resumes_the_task_and_the_next_run_reads_the_decision() {
    let f = fixture().await;
    let (alpha, run) = host_repository_run(&f).await;
    let task = task_of(&f, run).await;
    let token = f.run_token(run).await;
    f.ok(
        &token,
        "ask_for_folder",
        json!({"path": "/opt/go", "why": "go", "on_path": "bin"}),
    )
    .await;
    f.complete(run, finished("Need a folder.", None)).await;
    assert_eq!(f.status(task).await, "blocked");

    let folder = RepoService::new(&f.engine.db)
        .tool_folders(alpha)
        .await
        .unwrap()
        .remove(0);
    f.engine
        .decide_tool_folder(folder.id, f.owner, true)
        .await
        .unwrap();
    assert_eq!(f.status(task).await, "in_progress");

    let next: Uuid = sqlx::query_scalar(
        "select id from runs where issue_id = ? and id != ? order by created_at desc limit 1",
    )
    .bind(task)
    .bind(run)
    .fetch_one(&f.engine.db.pool)
    .await
    .expect("the decision starts a turn again");
    f.run_token(next).await;
    let next = RunService::new(&f.engine.db).get(next).await.unwrap();
    let input: Value = serde_json::from_str(
        &fs::read_to_string(Path::new(&next.artifact_dir).join("input.json")).unwrap(),
    )
    .unwrap();
    let answer = input["blocked_answer"]["answer"]
        .as_str()
        .unwrap_or_default();
    assert!(
        answer.contains("`/opt/go`: approved"),
        "{}",
        input["blocked_answer"]
    );
}

#[tokio::test]
async fn an_onboarding_note_is_long_and_only_a_repositorys() {
    let f = fixture().await;
    let (alpha, _, run) = repository_run(&f).await;
    let token = f.run_token(run).await;
    let body = format!(
        "## Testing\n\nRun `just test`.\n\n## Conventions\n\n{}",
        "Keep it short. ".repeat(50)
    );
    assert!(body.chars().count() > 600);
    let saved = f
        .ok(
            &token,
            "save_note",
            json!({"scope": "repository", "kind": "onboarding", "title": "Working in alpha", "body": body}),
        )
        .await;
    assert_eq!(saved["saved"], "added", "{saved}");
    let stored: (String, String) =
        sqlx::query_as("select scope_ref, body from memories where kind = 'onboarding'")
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(stored, (alpha.to_string(), body.trim().to_string()));
    f.refused(
        &token,
        "save_note",
        json!({"scope": "project", "kind": "onboarding", "title": "Working here", "body": "Run the tests."}),
    )
    .await;
    let too_long = "x".repeat(4001);
    f.refused(
        &token,
        "save_note",
        json!({"scope": "repository", "kind": "onboarding", "title": "Working in alpha", "body": too_long}),
    )
    .await;
}

// --- Run token: recording a repository ------------------------------------

/// The repository's environment, two commands and command files as stored.
async fn recorded(f: &Fixture, repo: Uuid) -> (Option<String>, String, String, String) {
    sqlx::query_as(
        "select environment, setup_command, format_command, command_files from repos where id = ?",
    )
    .bind(repo)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap()
}

/// Who set each recorded field of `repo`, and the run that did, by field.
async fn recordings(f: &Fixture, repo: Uuid) -> Vec<(String, String, Option<Uuid>)> {
    sqlx::query_as(
        "select field, set_by, run_id from repo_recordings where repo_id = ? and field in ('environment', 'setup', 'format') order by field",
    )
    .bind(repo)
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap()
}

/// Done when 1, the tool's half: a Makefile repository with no flake records
/// `host`, its setup and no format, and the reply says what the repository
/// now holds.
#[tokio::test]
async fn record_repository_records_the_environment_and_both_commands() {
    let f = fixture().await;
    let (alpha, _, run) = repository_run(&f).await;
    let token = f.run_token(run).await;
    let reply = f
        .ok(
            &token,
            "record_repository",
            json!({"environment": "host", "setup": "make setup", "format": "", "files": "Makefile"}),
        )
        .await;
    assert_eq!(
        reply["recorded"],
        json!({"environment": "host", "setup_command": "make setup", "format_command": ""}),
        "{reply}"
    );
    assert_eq!(reply["kept"], json!([]), "{reply}");
    assert_eq!(
        recorded(&f, alpha).await,
        (
            Some("host".into()),
            "make setup".into(),
            String::new(),
            "Makefile".into()
        )
    );
    assert_eq!(
        recordings(&f, alpha).await,
        [
            ("environment".into(), "run".into(), Some(run)),
            ("format".into(), "run".into(), Some(run)),
            ("setup".into(), "run".into(), Some(run)),
        ]
    );
    let at: Option<String> =
        sqlx::query_scalar("select commands_recorded_at from repos where id = ?")
            .bind(alpha)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert!(at.is_some(), "an empty format is recorded as none");
}

/// Done when 4, the tool's half: the recipe a justfile names is recorded
/// exactly as given, and a later run's recording replaces an earlier run's.
#[tokio::test]
async fn record_repository_keeps_the_exact_command_and_replaces_a_runs_recording() {
    let f = fixture().await;
    let (alpha, _, run) = repository_run(&f).await;
    let token = f.run_token(run).await;
    f.ok(
        &token,
        "record_repository",
        json!({"environment": "host", "setup": "just setup", "format": "just fmt"}),
    )
    .await;
    let reply = f
        .ok(
            &token,
            "record_repository",
            json!({"environment": "flake", "setup": "just bootstrap", "format": "just fmt"}),
        )
        .await;
    assert_eq!(
        reply["recorded"]["setup_command"], "just bootstrap",
        "{reply}"
    );
    let (environment, setup, format, _) = recorded(&f, alpha).await;
    assert_eq!(
        (environment.as_deref(), setup.as_str(), format.as_str()),
        (Some("flake"), "just bootstrap", "just fmt")
    );
}

/// A value a person set is never replaced by a run, and the reply says so.
#[tokio::test]
async fn record_repository_keeps_what_a_person_set_and_says_so() {
    let f = fixture().await;
    let (alpha, _, run) = repository_run(&f).await;
    let pool = &f.engine.db.pool;
    sqlx::query("update repos set setup_command = 'make deps' where id = ?")
        .bind(alpha)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("insert into repo_recordings (repo_id, field, set_by, user_id, set_at) values (?, 'setup', 'person', ?, ?)")
        .bind(alpha).bind(f.owner).bind(Utc::now().to_rfc3339())
        .execute(pool).await.unwrap();
    let token = f.run_token(run).await;
    let reply = f
        .ok(
            &token,
            "record_repository",
            json!({"environment": "host", "setup": "make setup", "format": "make fmt"}),
        )
        .await;
    assert_eq!(
        reply["recorded"],
        json!({"environment": "host", "setup_command": "make deps", "format_command": "make fmt"}),
        "{reply}"
    );
    assert_eq!(
        reply["kept"],
        json!([{"field": "setup", "value": "make deps", "why": "a person set it"}]),
        "{reply}"
    );
    let (_, setup, format, _) = recorded(&f, alpha).await;
    assert_eq!((setup.as_str(), format.as_str()), ("make deps", "make fmt"));
    let setup_by: String = sqlx::query_scalar(
        "select set_by from repo_recordings where repo_id = ? and field = 'setup'",
    )
    .bind(alpha)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(setup_by, "person");
}

/// Refused, and nothing written: an environment the runner does not know, a
/// file outside the tree, and a run with no repository.
#[tokio::test]
async fn record_repository_refuses_what_it_cannot_record() {
    let f = fixture().await;
    let (alpha, _, run) = repository_run(&f).await;
    let token = f.run_token(run).await;
    for arguments in [
        json!({"environment": "docker", "setup": "make setup", "format": ""}),
        json!({"environment": "host", "setup": "make setup", "format": "", "files": "../secrets"}),
        json!({"environment": "host", "setup": "make setup", "format": "", "files": "/etc/passwd"}),
        json!({"environment": "host", "setup": "x".repeat(5000), "format": ""}),
    ] {
        f.refused(&token, "record_repository", arguments).await;
    }
    assert_eq!(
        recorded(&f, alpha).await,
        (None, String::new(), String::new(), String::new())
    );
    assert!(recordings(&f, alpha).await.is_empty());

    let none = f.run_token(f.run).await;
    let refused = f
        .refused(
            &none,
            "record_repository",
            json!({"environment": "host", "setup": "", "format": ""}),
        )
        .await;
    assert!(refused.contains("this run has no repository"), "{refused}");
}

#[tokio::test]
async fn search_finds_the_projects_other_repositories_notes_by_name() {
    let f = fixture().await;
    let (_, beta, run) = repository_run(&f).await;
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, created_at, updated_at) values (?,?,'repository',?,'gotcha','beta needs a socket','Start the daemon first.',?,?)")
        .bind(Uuid::now_v7()).bind(f.workspace).bind(beta.to_string()).bind(&now).bind(&now)
        .execute(&f.engine.db.pool).await.unwrap();
    let token = f.run_token(run).await;
    let found = f
        .ok(&token, "search_notes", json!({"query": "socket"}))
        .await;
    let notes = found["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{found}");
    assert_eq!(notes[0]["title"], "beta needs a socket");
    assert_eq!(notes[0]["repository"], "beta", "{found}");

    let none = f.run_token(f.run).await;
    let found = f
        .ok(&none, "search_notes", json!({"query": "socket"}))
        .await;
    assert!(found["notes"].as_array().unwrap().is_empty(), "{found}");
}

// --- Run token: reading and scope -------------------------------------------

#[tokio::test]
async fn a_run_token_reads_its_task_and_is_refused_on_another() {
    let f = fixture().await;
    f.engine
        .comment(
            f.task,
            hulahoop_core::AuthorType::Human,
            None,
            "Use the blue one.",
            false,
        )
        .await
        .unwrap();
    f.engine
        .comment(
            f.other,
            hulahoop_core::AuthorType::Human,
            None,
            "Secret.",
            false,
        )
        .await
        .unwrap();
    let token = f.run_token(f.run).await;

    let task = f.ok(&token, "read_task", json!({})).await;
    assert_eq!(task["id"], f.task.to_string());
    assert_eq!(task["key"], "TSK-1");
    assert_eq!(task["title"], "Task 1");
    assert_eq!(task["body"], "The body.");
    assert_eq!(task["status"], "in_progress");
    assert!(task["project"].is_null());
    assert!(task["pull_request"].is_null());
    let by_key = f.ok(&token, "read_task", json!({"task": "TSK-1"})).await;
    assert_eq!(by_key["id"], f.task.to_string());

    let comments = f.ok(&token, "read_comments", json!({})).await;
    let bodies: Vec<&str> = comments["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["body"].as_str().unwrap())
        .collect();
    assert!(bodies.contains(&"Use the blue one."), "{comments}");
    assert!(!bodies.contains(&"Secret."));

    for other in [json!(f.other.to_string()), json!("TSK-2")] {
        let said = f.refused(&token, "read_task", json!({"task": other})).await;
        assert!(
            said.contains("TSK-1"),
            "the refusal names the token's task: {said}"
        );
        f.refused(&token, "read_comments", json!({"task": other}))
            .await;
    }
    // Person tools are not a run's.
    for (tool, args) in [
        ("list_tasks", json!({})),
        ("comment", json!({"task": "TSK-2", "body": "hi"})),
        ("create_task", json!({"title": "Sneaky"})),
    ] {
        let result = f.call(&token, tool, args).await;
        assert_eq!(result["rpc_error"]["code"], -32602, "{tool}: {result}");
    }
    assert_eq!(
        f.count("select count(*) from comments where issue_id = ?", f.other)
            .await,
        1,
        "nothing changed on the other task"
    );
    let tasks: i64 = sqlx::query_scalar("select count(*) from issues")
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(tasks, 2);
}

#[tokio::test]
async fn the_other_run_tools_answer_in_their_documented_shape() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let artifacts = f.ok(&token, "list_artifacts", json!({})).await;
    assert!(artifacts["artifacts"].is_array(), "{artifacts}");
    // A repo-less task has no pull request.
    let pull = f.ok(&token, "read_pull_request", json!({})).await;
    assert!(pull.as_object().unwrap().contains_key("pull_request"));
    assert!(pull["pull_request"].is_null());
    // An id outside the task's artifacts is refused.
    f.refused(
        &token,
        "read_artifact",
        json!({"id": Uuid::now_v7().to_string()}),
    )
    .await;
}

#[tokio::test]
async fn a_run_token_dies_with_its_run() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    assert_eq!(f.rpc(&token, "ping", json!({})).await.0, 200);
    f.complete(f.run, finished("Fine.", Some("approved"))).await;
    assert_eq!(f.rpc(&token, "ping", json!({})).await.0, 401);

    // A cancelled run's token dies too.
    let g = fixture().await;
    let token = g.run_token(g.run).await;
    sqlx::query("update runs set status = 'cancelled' where id = ?")
        .bind(g.run)
        .execute(&g.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(g.rpc(&token, "ping", json!({})).await.0, 401);
}

#[tokio::test]
async fn a_run_token_opens_nothing_else() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let post = |path: &'static str, body: Value| {
        let req = f
            .http
            .post(format!("{}{path}", f.base))
            .bearer_auth(&token)
            .json(&body);
        async move { req.send().await.unwrap().status().as_u16() }
    };
    assert_eq!(
        post("/graphql", json!({"query": "{ me { id } }"})).await,
        401
    );
    assert_eq!(post("/internal/runs/claim", json!({})).await, 401);
    let spec = f
        .http
        .get(format!("{}/internal/runs/{}/spec", f.base, f.run))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(spec.status(), 401);
}

// --- Person token -----------------------------------------------------------

#[tokio::test]
async fn a_person_lists_creates_and_asks_what_changed() {
    let f = fixture().await;
    let token = f.person_token().await;
    let since = Utc::now().to_rfc3339();
    time::sleep(StdDuration::from_millis(20)).await;

    let projects = f.ok(&token, "list_projects", json!({})).await;
    assert!(projects["projects"].is_array());

    let created = f
        .ok(
            &token,
            "create_task",
            json!({"title": "Try MCP", "body": "From a tool."}),
        )
        .await;
    assert_eq!(created["status"], "backlog");
    let id: Uuid = created["id"].as_str().unwrap().parse().unwrap();
    let key = created["key"].as_str().unwrap().to_string();
    let stored = IssueService::new(&f.engine.db).get(id).await.unwrap();
    assert_eq!(
        (stored.title.as_str(), stored.body.as_str()),
        ("Try MCP", "From a tool.")
    );
    assert_eq!(stored.workspace_id, f.workspace);

    let listed = f.ok(&token, "list_tasks", json!({})).await;
    let keys: Vec<&str> = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["key"].as_str().unwrap())
        .collect();
    assert!(
        keys.contains(&key.as_str()) && keys.contains(&"TSK-1"),
        "{listed}"
    );

    // A move and a finished run, after `since`.
    f.engine
        .move_to(f.other, hulahoop_core::IssueStatus::Done)
        .await
        .unwrap();
    f.complete(f.run, json!({"status": "failed", "error": "boom"}))
        .await;

    let updates = f.ok(&token, "updates", json!({"since": since})).await;
    let moved = updates["tasks_moved"].as_array().unwrap();
    assert!(
        moved
            .iter()
            .any(|m| m["key"] == "TSK-2" && m["from"] == "in_progress" && m["to"] == "done"),
        "{updates}"
    );
    let runs = updates["runs_finished"].as_array().unwrap();
    assert!(
        runs.iter()
            .any(|r| r["id"] == f.run.to_string() && r["status"] == "failed"),
        "{updates}"
    );
    assert!(updates["questions_waiting"].is_array());
    assert!(updates["pull_requests_ready"].is_array());

    // Asked again from `now`, what already happened is not news.
    let now = updates["now"].as_str().expect("now").to_string();
    let later = f.ok(&token, "updates", json!({"since": now})).await;
    assert_eq!(later["tasks_moved"], json!([]), "{later}");
    assert_eq!(later["runs_finished"], json!([]), "{later}");

    // A person reads a task's runs and comments.
    let runs = f.ok(&token, "list_runs", json!({"task": "TSK-1"})).await;
    assert_eq!(runs["runs"].as_array().unwrap().len(), 2, "{runs}");
    let commented = f
        .ok(
            &token,
            "comment",
            json!({"task": key, "body": "Picked up."}),
        )
        .await;
    assert!(commented["id"].is_string());
    let read = f
        .ok(&token, "read_comments", json!({"task": id.to_string()}))
        .await;
    assert!(read["comments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["body"] == "Picked up."));
}

#[tokio::test]
async fn an_answer_resumes_a_blocked_task() {
    let f = fixture().await;
    let token = f.person_token().await;
    f.engine
        .comment(
            f.other,
            hulahoop_core::AuthorType::Agent,
            None,
            "Which database?",
            true,
        )
        .await
        .unwrap();
    f.engine
        .move_to(f.other, hulahoop_core::IssueStatus::Blocked)
        .await
        .unwrap();
    let waiting = f
        .ok(&token, "updates", json!({"since": Utc::now().to_rfc3339()}))
        .await;
    assert!(
        waiting["questions_waiting"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["key"] == "TSK-2" && q["question"] == "Which database?"),
        "a question asked before `since` still waits: {waiting}"
    );

    f.refused(
        &token,
        "answer_question",
        json!({"task": "TSK-2", "answer": "  "}),
    )
    .await;
    let answered = f
        .ok(
            &token,
            "answer_question",
            json!({"task": "tsk-2", "answer": "Postgres"}),
        )
        .await;
    assert_eq!(answered["key"], "TSK-2");
    assert_eq!(answered["status"], "in_progress");
    assert_eq!(f.status(f.other).await, "in_progress");
    let answers: i64 = sqlx::query_scalar(
        "select count(*) from comments where issue_id = ? and author_type = 'human' and body like '%Postgres%'",
    )
    .bind(f.other)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(answers, 1);
    // Not blocked any more: a second answer is refused.
    f.refused(
        &token,
        "answer_question",
        json!({"task": "TSK-2", "answer": "MySQL"}),
    )
    .await;
}

#[tokio::test]
async fn a_non_member_is_refused() {
    let f = fixture().await;
    let token = f.person_token().await;
    // A second workspace the owner of the first is not a member of.
    let foreign = Uuid::now_v7();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?, 'Elsewhere', 'elsewhere', 'ELS', ?)")
        .bind(foreign).bind(Utc::now()).execute(&f.engine.db.pool).await.unwrap();
    let hidden = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'ELS-1',1,'Hidden','in_progress',?,?)")
        .bind(hidden).bind(foreign).bind(Utc::now()).bind(Utc::now())
        .execute(&f.engine.db.pool).await.unwrap();

    let w = foreign.to_string();
    f.refused(&token, "list_tasks", json!({"workspace": w}))
        .await;
    f.refused(
        &token,
        "create_task",
        json!({"title": "In", "workspace": w}),
    )
    .await;
    f.refused(
        &token,
        "updates",
        json!({"since": Utc::now().to_rfc3339(), "workspace": w}),
    )
    .await;
    f.refused(&token, "list_notes", json!({"workspace": w}))
        .await;
    for task in [json!(hidden.to_string()), json!("ELS-1")] {
        f.refused(&token, "read_task", json!({"task": task})).await;
        f.refused(&token, "comment", json!({"task": task, "body": "hi"}))
            .await;
        // Nor may a task elsewhere be moved, stopped, restarted or re-ranked.
        f.refused(
            &token,
            "move_task",
            json!({"task": task, "status": "in_review"}),
        )
        .await;
        f.refused(&token, "cancel_run", json!({"task": task})).await;
        f.refused(&token, "retry_run", json!({"task": task})).await;
        f.refused(
            &token,
            "set_priority",
            json!({"task": task, "priority": "urgent"}),
        )
        .await;
        // Nor renamed, planned, handed over or abandoned.
        for (tool, args) in [
            ("update_task", json!({"task": task, "title": "Mine"})),
            ("set_milestone", json!({"task": task, "milestone": "none"})),
            ("set_assignee", json!({"task": task, "assignee": "none"})),
            ("abandon_task", json!({"task": task, "reason": "Mine."})),
        ] {
            f.refused(&token, tool, args).await;
        }
    }
    for tool in ["list_milestones", "list_agents"] {
        f.refused(&token, tool, json!({"workspace": w})).await;
    }
    f.refused(
        &token,
        "read_costs",
        json!({"period": "7d", "workspace": w}),
    )
    .await;
    let (status, priority): (String, String) =
        sqlx::query_as("select status, priority from issues where id = ?")
            .bind(hidden)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(
        (status.as_str(), priority.as_str()),
        ("in_progress", "medium")
    );
    assert_eq!(
        f.count(
            "select count(*) from issues where workspace_id = ?",
            foreign
        )
        .await,
        1
    );
    assert_eq!(
        f.count("select count(*) from comments where issue_id = ?", hidden)
            .await,
        0
    );
}

#[tokio::test]
async fn a_person_lists_and_archives_notes() {
    let f = fixture().await;
    let run_token = f.run_token(f.run).await;
    f.ok(
        &run_token,
        "save_note",
        json!({"scope": "workspace", "kind": "fact", "title": "Ports are random", "body": "The server picks a free port."}),
    )
    .await;
    let token = f.person_token().await;
    let notes = f.ok(&token, "list_notes", json!({})).await;
    let note = notes["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["title"] == "Ports are random")
        .unwrap_or_else(|| panic!("{notes}"))
        .clone();
    assert_eq!(note["archived"], false);
    let archived = f
        .ok(&token, "archive_note", json!({"id": note["id"]}))
        .await;
    assert_eq!(archived["archived"], true);
    let live = f.ok(&token, "list_notes", json!({})).await;
    assert!(!live["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == note["id"]));
    let all = f
        .ok(&token, "list_notes", json!({"include_archived": true}))
        .await;
    assert!(all["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == note["id"]));
}

// --- The call record --------------------------------------------------------

/// caller, tool, ok, run_id, issue_id, user_id
type CallRow = (
    String,
    String,
    i64,
    Option<Uuid>,
    Option<Uuid>,
    Option<Uuid>,
);

#[tokio::test]
async fn every_call_is_recorded() {
    let f = fixture().await;
    let run_token = f.run_token(f.run).await;
    let person = f.person_token().await;
    f.ok(&run_token, "read_task", json!({})).await;
    f.refused(&run_token, "read_task", json!({"task": "TSK-2"}))
        .await;
    f.ok(&person, "read_task", json!({"task": "TSK-2"})).await;

    let rows: Vec<CallRow> =
        sqlx::query_as(
            "select caller, tool, ok, run_id, issue_id, user_id from mcp_calls order by created_at, rowid",
        )
        .fetch_all(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(
        rows,
        vec![
            (
                "run".into(),
                "read_task".into(),
                1,
                Some(f.run),
                Some(f.task),
                None
            ),
            (
                "run".into(),
                "read_task".into(),
                0,
                Some(f.run),
                Some(f.task),
                None
            ),
            (
                "person".into(),
                "read_task".into(),
                1,
                None,
                Some(f.other),
                Some(f.owner)
            ),
        ]
    );
    let error: Option<String> = sqlx::query_scalar("select error from mcp_calls where ok = 0")
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert!(error.is_some_and(|e| !e.is_empty()));

    // A person reads the record through GraphQL.
    let query = format!(
        r#"{{ mcpCalls(issueId: "{}") {{ caller tool ok runId }} }}"#,
        f.task
    );
    let res: Value = f
        .http
        .post(format!("{}/graphql", f.base))
        .bearer_auth(SERVER_TOKEN)
        .json(&json!({ "query": query }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(res["errors"].is_null(), "{res}");
    let calls = res["data"]["mcpCalls"].as_array().unwrap();
    assert_eq!(calls.len(), 2, "{res}");
    assert!(calls
        .iter()
        .all(|c| c["runId"] == f.run.to_string() && c["caller"] == "run"));
    // Newest first.
    assert_eq!(calls[0]["ok"], false);
}

// --- Handing a run its tools -------------------------------------------------

/// Every tool the `hulahoop` skill tells an agent to call is one this server
/// serves to the token the skill's section speaks of. A rename here, or a
/// skill naming a tool that does not exist, fails this test.
#[test]
fn the_tools_skill_names_only_tools_this_server_serves() {
    let skill = TOOLS_SKILL;
    let (_, rest) = skill
        .split_once("## Inside a Hulahoop run")
        .expect("the skill has a section for runs");
    let (run, person) = rest
        .split_once("## In a person's own session")
        .expect("the skill has a section for a person's session");
    // Backticked words that are not tools: the server's name, verdict
    // values, and the arguments of `updates`.
    let not_tools = [
        "hulahoop",
        "approved",
        "changes_requested",
        "done",
        "now",
        "since",
    ];
    let tools_in = |text: &str| -> Vec<String> {
        text.split('`')
            .skip(1)
            .step_by(2)
            .filter(|word| {
                !word.is_empty()
                    && word.split('_').all(|part| {
                        !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase())
                    })
            })
            .filter(|word| !not_tools.contains(word))
            .map(str::to_string)
            .collect()
    };
    let in_run = tools_in(run);
    let in_person = tools_in(person);
    assert!(!in_run.is_empty() && !in_person.is_empty());
    for tool in &in_run {
        assert!(
            RUN_TOOLS.contains(&tool.as_str()),
            "the skill names `{tool}` for a run, which a run token is not served"
        );
    }
    for tool in &in_person {
        assert!(
            PERSON_TOOLS.contains(&tool.as_str()),
            "the skill names `{tool}` for a person, which a person is not served"
        );
    }
    for needed in ["record_verdict", "ask_question", "name_commit"] {
        assert!(
            in_run.iter().any(|tool| tool == needed),
            "the skill lacks `{needed}`"
        );
    }
}

/// The skill reaches the runner in the claim envelope, beside the run token,
/// and, like the token, never in `input.json`.
#[tokio::test]
async fn the_spec_hands_the_run_the_tools_skill_and_input_json_never_does() {
    let f = fixture().await;
    let res = f
        .http
        .get(format!("{}/internal/runs/{}/spec", f.base, f.run))
        .bearer_auth(SERVER_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let spec: Value = res.json().await.unwrap();
    assert_eq!(
        spec["tools_skill"].as_str(),
        Some(TOOLS_SKILL),
        "the spec carries the skill"
    );
    let run = RunService::new(&f.engine.db).get(f.run).await.unwrap();
    let input = fs::read_to_string(Path::new(&run.artifact_dir).join("input.json")).unwrap();
    let input: Value = serde_json::from_str(&input).unwrap();
    assert!(
        input.get("tools_skill").is_none(),
        "input.json names the skill"
    );
    assert!(!input.to_string().contains("## Inside a Hulahoop run"));
}

/// A run the runner stopped because the tools could not be reached is a
/// failure of the host: filed as `runner`, kept out of the run cap, and the
/// task stays where it is.
#[tokio::test]
async fn a_run_that_could_not_reach_the_tools_is_a_host_failure() {
    let f = fixture().await;
    let issue = IssueService::new(&f.engine.db).get(f.task).await.unwrap();
    let counted = f.engine.runs_since_cap(&issue).await.unwrap();
    let error = "the run could not reach Hulahoop's tools: the endpoint answered 401. The agent \
                 was not started, so nothing was spent and the task stays where it is. Check that \
                 the server is up (`hulahoop doctor`) and retry.";
    f.complete(
        f.run,
        json!({"status": "failed", "error": error, "stop_kind": "tools_unreachable"}),
    )
    .await;

    let run = RunService::new(&f.engine.db).get(f.run).await.unwrap();
    assert_eq!(run.status, "failed");
    assert_eq!(
        run.error.as_deref(),
        Some(error),
        "the reason is on the run"
    );
    assert_eq!(run.failure_category.as_deref(), Some("runner"));
    let issue = IssueService::new(&f.engine.db).get(f.task).await.unwrap();
    assert_eq!(issue.status, "in_progress", "the task stays where it is");
    assert_eq!(
        f.engine.runs_since_cap(&issue).await.unwrap(),
        counted - 1,
        "the stopped run is not counted against the cap"
    );
    assert!(f.review(f.run).await.is_none());
}

// --- Documentation ----------------------------------------------------------

#[tokio::test]
async fn the_docs_name_every_tool() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/MCP.md");
    let doc =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} is missing: {e}", path.display()));
    for needle in [
        "/mcp",
        "HULAHOOP_MCP_URL",
        "HULAHOOP_MCP_TOKEN",
        "hrt_",
        "hat_",
        "mcpCalls",
    ] {
        assert!(
            doc.contains(needle),
            "docs/MCP.md does not mention {needle}"
        );
    }
    // Every tool either token lists, with every argument its schema names.
    let f = fixture().await;
    for bearer in [f.run_token(f.run).await, f.person_token().await] {
        let (_, list) = f.rpc(&bearer, "tools/list", json!({})).await;
        for tool in list["result"]["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(
                doc.contains(&format!("`{name}`")),
                "docs/MCP.md misses `{name}`"
            );
            for arg in tool["inputSchema"]["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(arg, _)| arg)
            {
                assert!(
                    doc.contains(&format!("`{arg}`")),
                    "docs/MCP.md misses the argument `{arg}` of `{name}`"
                );
            }
        }
    }
}

/// The doc's one sentence on asked-only tools names each of them, and no
/// longer calls `mark_task` the only one.
#[test]
fn the_docs_name_every_asked_only_tool() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/MCP.md");
    let doc = fs::read_to_string(&path).unwrap();
    assert!(
        !doc.contains("`mark_task` is the one `asked_only` tool"),
        "docs/MCP.md still says mark_task is the only asked-only tool"
    );
    let sentence = doc
        .lines()
        .position(|line| line.contains("`asked_only` tools"))
        .map(|at| doc.lines().skip(at).take(3).collect::<Vec<_>>().join(" "))
        .expect("docs/MCP.md has a sentence naming the `asked_only` tools");
    for tool in ["mark_task", "rerun_failed_checks", "update_branch"] {
        assert!(
            sentence.contains(&format!("`{tool}`")),
            "the asked-only sentence misses `{tool}`: {sentence}"
        );
    }
}

/// The text markers are gone: no doc names one or says one is read, and no
/// tool describes itself by the line it replaced.
#[tokio::test]
async fn no_doc_or_tool_description_names_a_marker() {
    const MARKERS: [&str; 4] = [
        "HULAHOOP_VERDICT",
        "HULAHOOP_QUESTION",
        "HULAHOOP_COMMIT",
        "HULAHOOP_MEMORY",
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut docs = vec![root.join("README.md")];
    for entry in fs::read_dir(root.join("docs")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "md") {
            docs.push(path);
        }
    }
    for path in docs {
        let text = fs::read_to_string(&path).unwrap();
        for marker in MARKERS {
            assert!(
                !text.contains(marker),
                "{} still names {marker}",
                path.display()
            );
        }
    }
    let mcp = fs::read_to_string(root.join("docs/MCP.md")).unwrap();
    assert!(
        !mcp.to_lowercase().contains("marker"),
        "docs/MCP.md still speaks of markers"
    );

    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let (status, body) = f.rpc(&token, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{body}");
    for tool in body["result"]["tools"].as_array().unwrap() {
        let about = tool["description"].as_str().unwrap_or_default();
        assert!(
            !about.contains("marker") && !about.contains(" line would"),
            "{}: {about}",
            tool["name"]
        );
    }
}

/// A person moves a task as the board does: only where the workflow leads, with
/// their name on the move, and told which run the move set off.
#[tokio::test]
async fn a_person_moves_a_task_where_the_workflow_allows() {
    let f = fixture().await;
    let token = f.person_token().await;

    // In progress leads to In review, which a person owns: nothing starts.
    let moved = f
        .ok(
            &token,
            "move_task",
            json!({"task": "TSK-2", "status": "in_review"}),
        )
        .await;
    assert_eq!(moved["key"], "TSK-2");
    assert_eq!(moved["status"], "in_review");
    assert!(moved["started"].is_null(), "{moved}");
    let actor: Option<Uuid> = sqlx::query_scalar(
        "select actor_id from issue_events where issue_id = ? and kind = 'status'
          order by rowid desc limit 1",
    )
    .bind(f.other)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(actor, Some(f.owner), "the move is the caller's");

    // In review leads only to Done.
    let why = f
        .refused(
            &token,
            "move_task",
            json!({"task": "TSK-2", "status": "backlog"}),
        )
        .await;
    assert!(why.contains("Done"), "{why}");
    let same = f
        .refused(
            &token,
            "move_task",
            json!({"task": "TSK-2", "status": "in_review"}),
        )
        .await;
    assert!(same.contains("already"), "{same}");
    // Abandoning a task is not a move.
    f.refused(
        &token,
        "move_task",
        json!({"task": "TSK-2", "status": "cancelled"}),
    )
    .await;
    assert_eq!(
        IssueService::new(&f.engine.db)
            .get(f.other)
            .await
            .unwrap()
            .status,
        "in_review"
    );

    // Blocked leads back to In progress, which agents own: the move starts a
    // run, and the answer names it.
    sqlx::query("update issues set status = 'blocked' where id = ?")
        .bind(f.other)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let resumed = f
        .ok(
            &token,
            "move_task",
            json!({"task": "TSK-2", "status": "in_progress"}),
        )
        .await;
    assert_eq!(resumed["status"], "in_progress");
    let live: Vec<Uuid> = sqlx::query_scalar(
        "select id from runs where issue_id = ? and status in ('queued', 'running')",
    )
    .bind(f.other)
    .fetch_all(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(
        live.len(),
        1,
        "moving into an agents' status starts one run"
    );
    assert_eq!(resumed["started"]["run"], live[0].to_string());
    assert!(resumed["started"]["agent"].is_string(), "{resumed}");
}

/// Cancelling stops the task's live run and leaves the task where it is;
/// retrying starts that run again with the same agent.
#[tokio::test]
async fn a_person_cancels_and_retries_a_run() {
    let f = fixture().await;
    let token = f.person_token().await;

    // A run that is not this task's is not cancelled through it.
    f.refused(
        &token,
        "cancel_run",
        json!({"task": "TSK-2", "run": f.run.to_string()}),
    )
    .await;
    f.refused(&token, "cancel_run", json!({"task": "TSK-2"}))
        .await;
    // A live run is not retried over.
    let busy = f
        .refused(&token, "retry_run", json!({"task": "TSK-1"}))
        .await;
    assert!(busy.contains("in progress"), "{busy}");

    let cancelled = f.ok(&token, "cancel_run", json!({"task": "TSK-1"})).await;
    assert_eq!(cancelled["cancelled"], f.run.to_string());
    assert_eq!(cancelled["agent"], "Reviewer");
    assert_eq!(cancelled["status"], "in_progress", "the task stays put");
    let status: String = sqlx::query_scalar("select status from runs where id = ?")
        .bind(f.run)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");
    let none = f
        .refused(&token, "cancel_run", json!({"task": "TSK-1"}))
        .await;
    assert!(none.contains("no run in progress"), "{none}");

    let retried = f.ok(&token, "retry_run", json!({"task": "TSK-1"})).await;
    assert_eq!(retried["agent"], "Reviewer", "the same agent runs again");
    let run: Uuid = retried["run"].as_str().unwrap().parse().unwrap();
    assert_ne!(run, f.run);
    let status: String = sqlx::query_scalar("select status from runs where id = ?")
        .bind(run)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(status, "queued");

    // A task with no run, and a task whose last run succeeded, have nothing to retry.
    f.refused(&token, "retry_run", json!({"task": "TSK-2"}))
        .await;
}

#[tokio::test]
async fn a_person_changes_a_priority_and_a_run_cannot_do_any_of_it() {
    let f = fixture().await;
    let token = f.person_token().await;
    let set = f
        .ok(
            &token,
            "set_priority",
            json!({"task": "TSK-2", "priority": "urgent"}),
        )
        .await;
    assert_eq!(set["priority"], "urgent");
    assert_eq!(
        IssueService::new(&f.engine.db)
            .get(f.other)
            .await
            .unwrap()
            .priority,
        "urgent"
    );
    f.refused(
        &token,
        "set_priority",
        json!({"task": "TSK-2", "priority": "soon"}),
    )
    .await;

    // A run token has none of these, even for its own task.
    let run = f.run_token(f.run).await;
    for (tool, arguments) in [
        ("move_task", json!({"task": "TSK-1", "status": "in_review"})),
        ("cancel_run", json!({"task": "TSK-1"})),
        ("retry_run", json!({"task": "TSK-1"})),
        ("set_priority", json!({"task": "TSK-1", "priority": "low"})),
    ] {
        let result = f.call(&run, tool, arguments).await;
        assert!(result["rpc_error"].is_object(), "{tool}: {result}");
    }
    let issue = IssueService::new(&f.engine.db).get(f.task).await.unwrap();
    assert_eq!(
        (issue.status.as_str(), issue.priority.as_str()),
        ("in_progress", "medium")
    );
    let status: String = sqlx::query_scalar("select status from runs where id = ?")
        .bind(f.run)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(status, "queued");
}

/// An agent proposes a task; it is not one until a person accepts it, and an
/// accepted one lands in Backlog with where it came from.
#[tokio::test]
async fn a_run_proposes_a_task_and_a_person_accepts_it() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    let person = f.person_token().await;
    let tasks_before = f
        .count(
            "select count(*) from issues where workspace_id = ?",
            f.workspace,
        )
        .await;

    let proposed = f
        .ok(
            &run,
            "propose_task",
            json!({"title": "Retry a failed upload", "body": "The upload gives up on the first error.", "reason": "seen in the log, outside this task"}),
        )
        .await;
    assert_eq!(proposed["proposed"], true);
    assert_eq!(
        f.count(
            "select count(*) from issues where workspace_id = ?",
            f.workspace
        )
        .await,
        tasks_before,
        "a proposal files no task"
    );

    let listed = f.ok(&person, "list_proposals", json!({})).await;
    let open = listed["proposals"].as_array().unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0]["title"], "Retry a failed upload");
    assert_eq!(open[0]["proposed_by"], "Reviewer");
    assert_eq!(open[0]["from_task"], "TSK-1");
    assert_eq!(open[0]["state"], "open");

    let accepted = f
        .ok(
            &person,
            "accept_proposal",
            json!({"proposal": proposed["id"], "priority": "high"}),
        )
        .await;
    assert_eq!(accepted["state"], "accepted");
    assert_eq!(
        accepted["task"]["status"], "backlog",
        "it starts nothing by itself"
    );
    let key = accepted["task"]["key"].as_str().unwrap();
    let task = f.ok(&person, "read_task", json!({"task": key})).await;
    let body = task["body"].as_str().unwrap_or_default();
    assert!(
        body.starts_with("The upload gives up on the first error."),
        "{task}"
    );
    assert!(
        body.ends_with(
            "Proposed by Reviewer while working on TSK-1: seen in the log, outside this task"
        ),
        "{body}"
    );
    assert_eq!(task["priority"], "high");

    assert!(
        f.ok(&person, "list_proposals", json!({})).await["proposals"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let done = f
        .ok(&person, "list_proposals", json!({"state": "accepted"}))
        .await;
    assert_eq!(done["proposals"][0]["task"], key);
    let again = f
        .refused(
            &person,
            "accept_proposal",
            json!({"proposal": proposed["id"]}),
        )
        .await;
    assert!(again.contains("already accepted"), "{again}");
}

/// A dismissed idea is not filed again and an open one is not filed twice:
/// the exact-title check stands beside the list of open proposals.
#[tokio::test]
async fn a_proposal_of_the_same_title_is_not_repeated() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    let person = f.person_token().await;

    let first = propose(&f, &run, "Rename the module", None).await;
    assert_eq!(first["proposed"], json!(true), "{first}");
    let twice = propose(&f, &run, "rename the MODULE", None).await;
    assert_eq!(
        (twice["proposed"].clone(), twice["already"].clone()),
        (json!(false), json!("open"))
    );
    assert_eq!(twice["id"], first["id"]);

    let dismissed = f
        .ok(
            &person,
            "dismiss_proposal",
            json!({"proposal": first["id"]}),
        )
        .await;
    assert_eq!(dismissed["state"], "dismissed");
    let after = propose(&f, &run, "Rename the module", None).await;
    assert_eq!(after["already"], "dismissed");

    // A person cannot propose, and a run cannot accept.
    assert!(!f
        .tool_names(&person)
        .await
        .contains(&"propose_task".to_string()));
    assert!(!f
        .tool_names(&run)
        .await
        .contains(&"accept_proposal".to_string()));
}

/// `propose_task` with `title`, a body and a reason, and `seen` when given.
async fn propose(f: &Fixture, token: &str, title: &str, seen: Option<&Value>) -> Value {
    let mut arguments = json!({"title": title, "body": "what to do", "reason": "why"});
    if let Some(seen) = seen {
        arguments["seen"] = seen.clone();
    }
    f.ok(token, "propose_task", arguments).await
}

/// An open proposal another run filed `minutes` ago from TSK-2, in `project`.
async fn proposed_before(f: &Fixture, project: Option<Uuid>, title: &str, minutes: i64) -> Uuid {
    proposal_in_state(f, project, title, minutes, "open").await
}

async fn proposal_in_state(
    f: &Fixture,
    project: Option<Uuid>,
    title: &str,
    minutes: i64,
    state: &str,
) -> Uuid {
    let id = Uuid::now_v7();
    let at = (Utc::now() - Duration::minutes(minutes)).to_rfc3339();
    sqlx::query("insert into task_proposals (id, workspace_id, project_id, issue_id, title, body, reason, state, created_at) values (?,?,?,?,?,'what','why',?,?)")
        .bind(id).bind(f.workspace).bind(project).bind(f.other).bind(title).bind(state).bind(at)
        .execute(&f.engine.db.pool).await.unwrap();
    id
}

/// A project in the fixture's workspace.
async fn new_project(f: &Fixture, name: &str, prefix: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,?,?,?)",
    )
    .bind(id)
    .bind(f.workspace)
    .bind(name)
    .bind(prefix)
    .bind(Utc::now().to_rfc3339())
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    id
}

/// How many proposals the fixture's run has filed.
async fn filed_by_run(f: &Fixture) -> i64 {
    sqlx::query_scalar("select count(*) from task_proposals where run_id = ?")
        .bind(f.run)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap()
}

fn shown_titles(result: &Value) -> Vec<String> {
    result["open"]
        .as_array()
        .unwrap_or_else(|| panic!("no open list: {result}"))
        .iter()
        .map(|entry| entry["title"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_run_files_at_once_when_its_project_has_no_open_proposal() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    // Neither of these is an open proposal of the task's project (it has none).
    let elsewhere = new_project(&f, "Elsewhere", "ELS").await;
    proposed_before(&f, Some(elsewhere), "In another project", 5).await;
    proposal_in_state(&f, None, "Turned down", 5, "dismissed").await;

    let filed = propose(&f, &run, "Retry a failed upload", None).await;
    assert_eq!(filed["proposed"], json!(true), "{filed}");
    assert_eq!(filed["takes_effect"], "when a person accepts it");
    assert_eq!(filed_by_run(&f).await, 1);
}

#[tokio::test]
async fn open_proposals_are_shown_first_and_a_call_naming_the_newest_files() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    proposed_before(&f, None, "Oldest idea", 30).await;
    let newest = proposed_before(&f, None, "Newest idea", 10).await;
    proposed_before(&f, None, "Middle idea", 20).await;

    let shown = propose(&f, &run, "Retry a failed upload", None).await;
    assert_eq!(shown["proposed"], json!(false), "{shown}");
    assert_eq!(
        shown_titles(&shown),
        ["Newest idea", "Middle idea", "Oldest idea"]
    );
    assert_eq!(shown["open"][0]["from_task"], "TSK-2");
    assert_eq!(
        shown["open"][0].as_object().map(|entry| entry.len()),
        Some(2),
        "an entry is its title and from_task: {shown}"
    );
    assert_eq!(shown["newest"], json!(newest.to_string()));
    assert_eq!(shown["not_shown"], json!(0));
    let next = shown["next"].as_str().unwrap_or_default();
    assert!(
        next.contains("seen") && next.contains(&newest.to_string()),
        "{next}"
    );
    assert_eq!(filed_by_run(&f).await, 0, "a shown list files nothing");

    let filed = propose(&f, &run, "Retry a failed upload", Some(&shown["newest"])).await;
    assert_eq!(filed["proposed"], json!(true), "{filed}");
    assert_eq!(filed_by_run(&f).await, 1);
}

#[tokio::test]
async fn a_stale_seen_shows_the_list_again_with_the_newer_one_first() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    proposed_before(&f, None, "First idea", 20).await;
    let shown = propose(&f, &run, "Retry a failed upload", None).await;
    let seen = shown["newest"].clone();

    // Another run files one between the two calls.
    let newer = proposed_before(&f, None, "Filed in between", 1).await;
    let again = propose(&f, &run, "Retry a failed upload", Some(&seen)).await;
    assert_eq!(again["proposed"], json!(false), "{again}");
    assert_eq!(shown_titles(&again), ["Filed in between", "First idea"]);
    assert_eq!(again["newest"], json!(newer.to_string()));
    assert_eq!(filed_by_run(&f).await, 0);

    let filed = propose(&f, &run, "Retry a failed upload", Some(&again["newest"])).await;
    assert_eq!(filed["proposed"], json!(true), "{filed}");
}

#[tokio::test]
async fn a_seen_that_is_not_an_id_is_refused() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    proposed_before(&f, None, "First idea", 20).await;
    let refused = f
        .refused(
            &run,
            "propose_task",
            json!({"title": "Retry", "body": "what", "reason": "why", "seen": "the newest"}),
        )
        .await;
    assert!(refused.contains("seen is not an id"), "{refused}");
}

/// The bound: the same project as the run's task, open only, the 30 newest.
#[tokio::test]
async fn the_shown_list_is_the_projects_thirty_newest_open_proposals() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    let shop = new_project(&f, "Shop", "SHP").await;
    sqlx::query("update issues set project_id = ? where id = ?")
        .bind(shop)
        .bind(f.task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    for n in 1..=32 {
        proposed_before(&f, Some(shop), &format!("Shop idea {n}"), 100 + n).await;
    }
    let elsewhere = new_project(&f, "Elsewhere", "ELS").await;
    proposed_before(&f, Some(elsewhere), "Another project's idea", 1).await;
    proposed_before(&f, None, "An idea of no project", 1).await;
    proposal_in_state(&f, Some(shop), "Accepted idea", 1, "accepted").await;
    proposal_in_state(&f, Some(shop), "Dismissed idea", 1, "dismissed").await;

    let shown = propose(&f, &run, "Retry a failed upload", None).await;
    let titles = shown_titles(&shown);
    assert_eq!(titles.len(), 30, "{shown}");
    assert_eq!(shown["not_shown"], json!(2));
    let expected: Vec<String> = (1..=30).map(|n| format!("Shop idea {n}")).collect();
    assert_eq!(titles, expected, "the 30 newest, newest first");
}

/// One per run: the second is refused with what the run already proposed. A
/// same-title repeat and a shown list file nothing and do not use up the one.
#[tokio::test]
async fn a_run_proposes_one_task_and_a_second_is_refused_by_name() {
    let f = fixture().await;
    let run = f.run_token(f.run).await;
    proposed_before(&f, None, "Existing idea", 10).await;

    let repeat = propose(&f, &run, "existing IDEA", None).await;
    assert_eq!(repeat["already"], "open", "{repeat}");
    let shown = propose(&f, &run, "Rename the module", None).await;
    assert_eq!(shown["proposed"], json!(false), "{shown}");
    let filed = propose(&f, &run, "Rename the module", Some(&shown["newest"])).await;
    assert_eq!(filed["proposed"], json!(true), "{filed}");

    // Refused at once, whether or not it names the newest: no list first.
    for seen in [None, Some(filed["id"].clone())] {
        let mut arguments = json!({"title": "A second idea", "body": "what", "reason": "why"});
        if let Some(seen) = seen {
            arguments["seen"] = seen;
        }
        let refused = f.refused(&run, "propose_task", arguments).await;
        assert!(
            refused.contains(r#"this run already proposed "Rename the module""#)
                && refused.contains("a run proposes one task"),
            "{refused}"
        );
    }
    assert_eq!(filed_by_run(&f).await, 1);
}

/// The higher bar, in the tool's description and in the run contract.
#[tokio::test]
async fn propose_task_says_one_per_run_and_not_for_polish() {
    let f = fixture().await;
    let token = f.run_token(f.run).await;
    let (status, body) = f.rpc(&token, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{body}");
    let tool = body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "propose_task")
        .cloned()
        .unwrap();
    let about = tool["description"].as_str().unwrap_or_default();
    for phrase in [
        "a bug outside the task, work the task leaves unfinished, or debt that will cost someone later",
        "Not for polish, a nicety or a small tidy-up",
        "One per run.",
        "the first call files nothing and shows them",
    ] {
        assert!(about.contains(phrase), "{phrase:?} not in {about}");
    }
    assert!(!about.contains("At most 3"), "{about}");
    let seen = &tool["inputSchema"]["properties"]["seen"];
    assert_eq!(seen["type"], "string", "{tool}");
    let required = tool["inputSchema"]["required"].to_string();
    assert!(!required.contains("seen"), "seen is optional: {required}");

    for phrase in [
        "Polish, a nicety or a small tidy-up is not proposed",
        "A run proposes one task",
        "the first call files nothing and shows them",
    ] {
        assert!(
            CONTRACT.contains(phrase),
            "{phrase:?} not in the run contract"
        );
    }
    assert!(!CONTRACT.contains("at most three a run"));
}

/// The docs that describe proposals say the same as the tool.
#[test]
fn the_docs_describe_the_higher_bar_and_the_shown_list() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mcp = fs::read_to_string(root.join("docs/MCP.md")).unwrap();
    let section = &mcp[mcp.find("### `propose_task`").unwrap()..];
    let section = &section[..section[4..]
        .find("\n### ")
        .map_or(section.len(), |end| end + 4)];
    for phrase in ["One per run", "`seen`", "not_shown", "30", "polish"] {
        assert!(
            section.contains(phrase),
            "{phrase:?} not in docs/MCP.md's propose_task"
        );
    }
    assert!(!section.contains("At most 3 per run"), "{section}");

    let design = fs::read_to_string(root.join("docs/DESIGN.md")).unwrap();
    let line = design
        .lines()
        .find(|line| line.contains("**Proposed tasks in the Inbox**"))
        .unwrap();
    assert!(
        line.contains("newest first") && !line.contains("oldest first"),
        "{line}"
    );
    assert!(
        line.contains("not counted in the Inbox badge or the Dock badge"),
        "{line}"
    );
    assert!(!line.contains("count in the Inbox badge"), "{line}");
}

const DONE_WHEN: &str = "## Done when\n\n- [ ] The form is centred\n- [ ] There are no tabs\n";

async fn describe(f: &Fixture, task: Uuid, body: &str) {
    sqlx::query("update issues set body = ? where id = ?")
        .bind(body)
        .bind(task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
}

async fn description(f: &Fixture, task: Uuid) -> String {
    sqlx::query_scalar("select body from issues where id = ?")
        .bind(task)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap()
}

/// A tick is a turn result: recorded at the call, written into the task's
/// description when the turn ends with a verdict.
#[tokio::test]
async fn a_ticked_item_shows_when_the_turn_ends_with_a_verdict() {
    let f = fixture().await;
    describe(&f, f.task, DONE_WHEN).await;
    let run = f.run_token(f.run).await;
    let person = f.person_token().await;

    let listed = f.ok(&run, "read_checklist", json!({"list": "task"})).await;
    assert_eq!(
        (listed["done"].clone(), listed["total"].clone()),
        (json!(0), json!(2))
    );
    assert_eq!(
        listed["items"][1],
        json!({"number": 2, "text": "There are no tabs", "done": false})
    );

    let ticked = f
        .ok(&run, "check_item", json!({"list": "task", "item": 2}))
        .await;
    assert_eq!(ticked["text"], "There are no tabs");
    assert_eq!(
        description(&f, f.task).await,
        DONE_WHEN,
        "nothing is written until the turn ends"
    );

    f.ok(&run, "record_verdict", json!({"verdict": "approved"}))
        .await;
    f.complete(f.run, finished("Looks right.", None)).await;

    assert_eq!(
        description(&f, f.task).await,
        "## Done when\n\n- [ ] The form is centred\n- [x] There are no tabs\n"
    );
    let after = f
        .ok(
            &person,
            "read_checklist",
            json!({"task": "TSK-1", "list": "task"}),
        )
        .await;
    assert_eq!(
        (after["done"].clone(), after["total"].clone()),
        (json!(1), json!(2))
    );
}

/// A turn that ends without a verdict ticks nothing, and an item is found by
/// its text when the description changed under the agent.
#[tokio::test]
async fn a_turn_without_a_verdict_ticks_nothing_and_an_edit_does_not_move_a_tick() {
    let f = fixture().await;
    describe(&f, f.task, DONE_WHEN).await;
    let run = f.run_token(f.run).await;
    f.ok(&run, "check_item", json!({"list": "task", "item": 1}))
        .await;
    f.ok(&run, "check_item", json!({"list": "task", "item": 2}))
        .await;
    f.ok(
        &run,
        "check_item",
        json!({"list": "task", "item": 2, "done": false}),
    )
    .await;

    let refused = f
        .refused(&run, "check_item", json!({"list": "task", "item": 3}))
        .await;
    assert!(refused.contains("items 1 to 2"), "{refused}");
    let no_plan = f
        .refused(&run, "check_item", json!({"list": "plan", "item": 1}))
        .await;
    assert!(no_plan.contains("no checklist items"), "{no_plan}");

    // A person puts a new item first while the agent works.
    describe(&f, f.task, "## Done when\n\n- [ ] A new first item\n- [ ] The form is centred\n- [ ] There are no tabs\n").await;
    f.complete(f.run, finished("I stopped here.", None)).await;
    assert!(
        !description(&f, f.task).await.contains("[x]"),
        "no verdict, no tick"
    );

    // The next turn records the same ticks and ends with a verdict.
    let answered = f.person_token().await;
    f.ok(
        &answered,
        "answer_question",
        json!({"task": "TSK-1", "answer": "carry on"}),
    )
    .await;
    let next: Uuid = sqlx::query_scalar(
        "select id from runs where issue_id = ? and status in ('queued', 'running') limit 1",
    )
    .bind(f.task)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    let token = f.run_token(next).await;
    f.ok(&token, "check_item", json!({"list": "task", "item": 2}))
        .await;
    describe(&f, f.task, "## Done when\n\n- [ ] Yet another\n- [ ] A new first item\n- [ ] The form is centred\n- [ ] There are no tabs\n").await;
    f.ok(&token, "record_verdict", json!({"verdict": "done"}))
        .await;
    f.complete(next, finished("Done.", None)).await;
    assert_eq!(
        description(&f, f.task).await,
        "## Done when\n\n- [ ] Yet another\n- [ ] A new first item\n- [x] The form is centred\n- [ ] There are no tabs\n",
        "the tick stays with the item it was given to"
    );
}
