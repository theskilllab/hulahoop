//! Acceptance tests for "a proposed split is accepted by answering in your own
//! words, by a button in the app, or through Lumi" (see the task's plan).
//!
//! The contract these tests fix:
//! - A typed answer to a split question is read by the decision model: one
//!   `choice` question `split_answer` with `accept`, `accept_with_change`,
//!   `reject` and `unclear`. Only `accept` at 0.8 or more files sub-tasks.
//! - An answer that is exactly `accept_split` or `reject_split` is a command
//!   and is never sent to the model.
//! - Without a model, or when it fails, a typed answer does neither.
//! - An unclear answer changes nothing; the person is asked once per proposal.
//! - `reject_split` is a person tool; GraphQL has `Issue.splitProposal`,
//!   `acceptSplit` and `rejectSplit`; Lumi has `accept_split`/`reject_split`.
//! - The question names no tool and no Lumi.
//! - A split identical to one a person rejected is not posted again.

use chrono::{Duration, Utc};
use hulahoop_core::IssueStatus;
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::decision;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::{IssueService, RunService};
use hulahoop_server::tasks::NewIssue;
use hulahoop_server::{auth, gql};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::time;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-tests";
const DECISION_KEY: &str = "sk-or-split-answers";

const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: @Architect\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: To do\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

const UNSURE: &str = "I could not tell whether that accepts the split or rejects it, so nothing changed and the proposal is still open. Say \"accept\" or \"reject\", or say what should be different.";
const NOTHING_READS: &str = "Nothing reads typed answers here (no decision model is connected, or it did not answer), so nothing changed and the proposal is still open. Use Accept split or Reject on the task; Reject takes your reason.";
const READ_AS_CHANGED: &str = "Read as: split, but changed. The proposal was rejected with your answer as the reason, so the next plan can propose the changed split.";
const NO_REASON: &str = "Rejected, with no reason given.";

/// What the fake Decisions API answers to `split_answer`, and what it was asked.
#[derive(Default)]
struct Fake {
    split_answer: Option<Value>,
    fails_with: Option<u16>,
    delay_ms: u64,
    asked: Vec<Value>,
}

async fn decisions_api(fake: Arc<Mutex<Fake>>) -> String {
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::{routing, Json, Router};
    async fn decide(
        State(fake): State<Arc<Mutex<Fake>>>,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        let (answer, fails_with, delay_ms) = {
            let mut fake = fake.lock().unwrap();
            fake.asked.push(body.clone());
            (fake.split_answer.clone(), fake.fails_with, fake.delay_ms)
        };
        if delay_ms > 0 {
            time::sleep(StdDuration::from_millis(delay_ms)).await;
        }
        if let Some(status) = fails_with {
            let error = json!({"error": {"message": "upstream is down"}});
            return (StatusCode::from_u16(status).unwrap(), Json(error));
        }
        let mut out = serde_json::Map::new();
        for key in body["questions"].as_object().unwrap().keys() {
            let reading = match key.as_str() {
                "greeting" => json!({"type": "noul", "noul": 0.99}),
                "split_answer" => answer.clone().unwrap_or(json!({"type": "refusal"})),
                _ => json!({"type": "refusal"}),
            };
            out.insert(key.clone(), reading);
        }
        let reply = json!({"id": "gen-1", "model": body["model"], "answers": out,
            "usage": {"input_tokens": 300, "output_tokens": 0, "cost": 0.00001}});
        (StatusCode::OK, Json(reply))
    }
    let app = Router::new()
        .route("/api/alpha/decisions", routing::post(decide))
        .with_state(fake);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

/// The model's reading of an answer: `winner` at `probability`.
fn reading(winner: &str, probability: f64) -> Value {
    json!({"type": "choice", "choice": winner,
        "probabilities": {winner: probability, "unclear": 1.0 - probability},
        "confidence": probability})
}

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    shop: Uuid,
    architect: Uuid,
    fake: Arc<Mutex<Fake>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Project Shop (`SHP`) with repositories `api` and `docs`, an Architect who
/// plans in To do, and a fake decision model that is not connected yet.
async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-split-answers-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let then = Utc::now() - Duration::minutes(10);
    let shop = Uuid::now_v7();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Shop','SHP',?)")
        .bind(shop).bind(workspace).bind(then)
        .execute(&db.pool).await.unwrap();
    let repos = [Uuid::now_v7(), Uuid::now_v7()];
    for (minute, (id, name)) in repos.iter().zip(["api", "docs"]).enumerate() {
        sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, description, created_at, onboarded_at) values (?,?,?,?,'main','1','',?, '2026-01-01T00:00:00Z')")
            .bind(id).bind(shop).bind(name).bind(format!("/srv/{name}"))
            .bind(then + Duration::minutes(minute as i64))
            .execute(&db.pool).await.unwrap();
    }
    let (architect, developer) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [(architect, "Architect"), (developer, "Developer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        for repo in repos {
            sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'',?)")
                .bind(id).bind(repo).bind(then)
                .execute(&db.pool).await.unwrap();
        }
    }
    let fake = Arc::new(Mutex::new(Fake::default()));
    let mut engine = Engine::new(db);
    engine.decision_api = decisions_api(fake.clone()).await;
    engine.decision_timeout = StdDuration::from_millis(700);
    let engine = Arc::new(engine);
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
        architect,
        fake,
    }
}

/// Two sub-tasks: a column in `api`, then its docs.
fn two_parts() -> Value {
    json!([
        {"title": "Add the column", "plan": "## Column\n\nAdd it.\n", "repository": "api"},
        {"title": "Document the column", "plan": "## Docs\n\nSay so.\n", "repository": "docs"}
    ])
}

impl Fixture {
    async fn connect_model(&self) {
        self.engine
            .set_agent_key(decision::ENTRY, DECISION_KEY)
            .await
            .unwrap();
        self.fake.lock().unwrap().asked.clear();
    }

    fn model_reads(&self, winner: &str, probability: f64) {
        self.fake.lock().unwrap().split_answer = Some(reading(winner, probability));
    }

    /// The `split_answer` questions the model was sent.
    fn split_questions_asked(&self) -> usize {
        let asked = self.fake.lock().unwrap().asked.clone();
        asked
            .iter()
            .filter(|body| body["questions"].get("split_answer").is_some())
            .count()
    }

    async fn file(&self) -> Uuid {
        let task = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                title: "Store the plus sign".into(),
                body: "Keep `+`.".into(),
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

    async fn key(&self, task: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .issue_key
    }

    async fn status(&self, task: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .status
    }

    async fn pinned_id(&self, task: Uuid) -> Option<Uuid> {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .pinned_comment_id
    }

    async fn live_run(&self, task: Uuid) -> Option<Uuid> {
        sqlx::query_scalar("select id from runs where issue_id = ? and status in ('queued', 'running') order by created_at desc limit 1")
            .bind(task).fetch_optional(&self.engine.db.pool).await.unwrap()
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
        self.spec(run).await["mcp_token"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn input(&self, run: Uuid) -> Value {
        let spec = self.spec(run).await;
        let path = spec["input_path"].as_str().expect("an input path");
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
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
            return Err(body["error"]["message"].to_string());
        }
        let text = body["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if body["result"]["isError"] == true {
            return Err(text);
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| panic!("{tool}: not JSON: {text}")))
    }

    async fn person(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let token = self.person_token().await;
        self.call(&token, tool, arguments).await
    }

    /// A person's answer to the task's question through `answer_question`.
    async fn answer(&self, task: Uuid, answer: &str) -> Value {
        let key = self.key(task).await;
        self.person("answer_question", json!({"task": key, "answer": answer}))
            .await
            .unwrap_or_else(|refusal| panic!("{answer:?} was refused: {refusal}"))
    }

    async fn propose(&self, run: Uuid, sub_tasks: Value) -> Value {
        let token = self.run_token(run).await;
        let arguments = json!({"sub_tasks": sub_tasks, "reason": "The parts ship apart."});
        self.call(&token, "propose_split", arguments)
            .await
            .unwrap_or_else(|refusal| panic!("propose_split was refused: {refusal}"))
    }

    async fn finish_planning(&self, run: Uuid) {
        let token = self.run_token(run).await;
        self.call(&token, "record_verdict", json!({"verdict": "done"}))
            .await
            .unwrap();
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

    /// The Architect's turn that is live on the task.
    async fn planning_run(&self, task: Uuid) -> Uuid {
        let run = self.live_run(task).await.expect("a planning turn runs");
        let agent = RunService::new(&self.engine.db)
            .get(run)
            .await
            .unwrap()
            .agent_id;
        assert_eq!(agent, self.architect);
        run
    }

    /// A planning turn proposes `sub_tasks` and ends; returns its run and what
    /// `propose_split` answered.
    async fn turn_proposes(&self, task: Uuid, sub_tasks: Value) -> (Uuid, Value) {
        let run = self.planning_run(task).await;
        let result = self.propose(run, sub_tasks).await;
        self.finish_planning(run).await;
        (run, result)
    }

    /// A new task planned to its proposal: blocked on the split question.
    async fn proposed(&self) -> (Uuid, Uuid) {
        let task = self.file().await;
        self.engine.move_to(task, IssueStatus::Todo).await.unwrap();
        let (run, _) = self.turn_proposes(task, two_parts()).await;
        assert_eq!(self.status(task).await, "blocked");
        (task, run)
    }

    async fn sub_tasks(&self, parent: Uuid) -> Vec<String> {
        sqlx::query_scalar("select i.title from issue_links l join issues i on i.id = l.issue_id where l.linked_id = ? and l.kind = 'part_of' order by l.position")
            .bind(parent).fetch_all(&self.engine.db.pool).await.unwrap()
    }

    /// `(state, dismiss_reason, rejected)` of each proposal, oldest first.
    async fn proposals(&self, task: Uuid) -> Vec<(String, Option<String>, bool)> {
        sqlx::query_as("select state, dismiss_reason, rejected_at is not null from split_proposals where issue_id = ? order by created_at")
            .bind(task).fetch_all(&self.engine.db.pool).await.unwrap()
    }

    async fn unclear_marked(&self, task: Uuid) -> bool {
        sqlx::query_scalar("select unclear_at is not null from split_proposals where issue_id = ? and state = 'open'")
            .bind(task).fetch_one(&self.engine.db.pool).await.unwrap()
    }

    /// `(author_type, body, answers_comment_id)` of every comment, oldest first.
    async fn comments(&self, task: Uuid) -> Vec<(String, String, Option<Uuid>)> {
        sqlx::query_as("select author_type, body, answers_comment_id from comments where issue_id = ? order by created_at, rowid")
            .bind(task).fetch_all(&self.engine.db.pool).await.unwrap()
    }

    async fn server_says(&self, task: Uuid, text: &str) -> usize {
        self.comments(task)
            .await
            .iter()
            .filter(|(author, body, _)| author == "server" && body.contains(text))
            .count()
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

    /// Lumi's proposal with one item, applied by the person through GraphQL.
    async fn lumi_applies(&self, action: &str, args: Value) -> Result<Value, String> {
        let proposal = json!({"title": "The split", "items": [
            {"group": "Tasks", "text": "Decide the split", "action": action, "args": args}
        ]});
        let message = Uuid::now_v7();
        sqlx::query("insert into lumi_messages (id, workspace_id, role, body, proposal, proposal_state, created_at) values (?,?,'lumi','',?,'open',?)")
            .bind(message).bind(self.workspace).bind(proposal.to_string()).bind(Utc::now().to_rfc3339())
            .execute(&self.engine.db.pool).await.unwrap();
        self.gql(format!(
            r#"mutation {{ applyLumiProposal(messageId: "{message}", items: [0]) {{ id }} }}"#
        ))
        .await
    }

    /// The parent follows its two sub-tasks, in order: they are queued and no
    /// run is claimed yet, so it is To do.
    async fn assert_accepted(&self, task: Uuid) {
        assert_eq!(
            self.sub_tasks(task).await,
            ["Add the column", "Document the column"],
            "{:?}",
            self.comments(task).await
        );
        assert_eq!(self.status(task).await, "todo");
        assert!(self.live_run(task).await.is_none(), "the parent waits");
        assert_eq!(self.proposals(task).await[0].0, "accepted");
    }

    /// Nothing changed: the proposal is open and the task blocked on the
    /// same pin.
    async fn assert_still_open(&self, task: Uuid, pin: Option<Uuid>) {
        assert_eq!(self.status(task).await, "blocked");
        assert_eq!(self.pinned_id(task).await, pin, "the pin does not move");
        assert_eq!(self.proposals(task).await, [("open".into(), None, false)]);
        assert!(self.sub_tasks(task).await.is_empty());
        assert!(self.live_run(task).await.is_none(), "no turn starts");
    }
}

/// Done when 1: "yes", read as accept, files the sub-tasks in order and the
/// parent waits; the question shows answered and the reading is stored, not
/// marked used.
#[tokio::test]
async fn a_yes_read_as_accept_files_the_sub_tasks() {
    let f = fixture().await;
    f.connect_model().await;
    let (task, run) = f.proposed().await;
    let question = f.pinned_id(task).await;
    f.model_reads("accept", 0.95);

    let result = f.answer(task, "yes").await;

    assert_eq!(result["split"], "accepted", "{result}");
    f.assert_accepted(task).await;
    assert_eq!(f.split_questions_asked(), 1);
    let comments = f.comments(task).await;
    assert!(
        comments
            .iter()
            .any(|(author, body, answers)| author == "human"
                && body.contains("yes")
                && *answers == question),
        "the question shows answered: {comments:?}"
    );
    let stored: Vec<(String, Option<String>, i64)> =
        sqlx::query_as("select kind, answer, used from decisions where run_id = ?")
            .bind(run)
            .fetch_all(&f.engine.db.pool)
            .await
            .unwrap();
    assert!(
        stored.contains(&("split_answer".into(), Some("accept".into()), 0)),
        "{stored:?}"
    );
}

/// Done when 1 and 4: the exact `accept_split` accepts with no model, and
/// with a model it is never sent to it.
#[tokio::test]
async fn typed_accept_split_accepts_without_reading() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let result = f.answer(task, "accept_split").await;
    assert_eq!(result["split"], "accepted", "{result}");
    f.assert_accepted(task).await;

    let g = fixture().await;
    g.connect_model().await;
    g.model_reads("reject", 0.99);
    let (task, _) = g.proposed().await;
    g.answer(task, " `Accept_Split` ").await;
    g.assert_accepted(task).await;
    assert_eq!(g.split_questions_asked(), 0, "a command is not read");
}

/// Done when 2: "no, keep it as one task" rejects; the next planning turn is
/// handed that text.
#[tokio::test]
async fn a_no_rejects_and_the_next_planning_turn_reads_it() {
    let f = fixture().await;
    f.connect_model().await;
    let (task, first) = f.proposed().await;
    f.model_reads("reject", 0.92);
    let reason = "no, keep it as one task";

    let result = f.answer(task, reason).await;

    assert_eq!(result["split"], "rejected", "{result}");
    assert_eq!(
        f.proposals(task).await,
        [("dismissed".into(), Some(reason.into()), true)]
    );
    assert!(f.sub_tasks(task).await.is_empty());
    let again = f.planning_run(task).await;
    assert_ne!(again, first);
    let input = f.input(again).await;
    let read = input["blocked_answer"]["answer"]
        .as_str()
        .unwrap_or_default();
    assert!(read.contains(reason), "{}", input["blocked_answer"]);
}

/// "Yes, but…" is a rejection with that reason, and the person is told so.
#[tokio::test]
async fn an_agreement_with_a_change_rejects_with_that_reason() {
    let f = fixture().await;
    f.connect_model().await;
    let (task, _) = f.proposed().await;
    f.model_reads("accept_with_change", 0.9);
    let reason = "yes, but do the second part first";

    let result = f.answer(task, reason).await;

    assert_eq!(result["split"], "rejected", "{result}");
    assert_eq!(result["note"], READ_AS_CHANGED, "{result}");
    assert_eq!(
        f.proposals(task).await,
        [("dismissed".into(), Some(reason.into()), true)]
    );
    assert_eq!(f.server_says(task, READ_AS_CHANGED).await, 1);
    assert!(f.sub_tasks(task).await.is_empty());
}

/// Done when 3: an unclear answer does neither; the person is asked once
/// per proposal and can still accept after.
#[tokio::test]
async fn an_unclear_answer_does_neither_and_asks_once() {
    let f = fixture().await;
    f.connect_model().await;
    let (task, _) = f.proposed().await;
    let pin = f.pinned_id(task).await;
    f.model_reads("unclear", 0.9);

    let result = f.answer(task, "hmm, what about the tests?").await;

    assert_eq!(result["split"], "unclear", "{result}");
    assert_eq!(result["note"], UNSURE, "{result}");
    f.assert_still_open(task, pin).await;
    assert!(f.unclear_marked(task).await);
    let kept: Vec<_> = f
        .comments(task)
        .await
        .into_iter()
        .filter(|(author, body, _)| author == "human" && body.contains("what about the tests"))
        .collect();
    assert_eq!(kept.len(), 1, "the text is kept");
    assert_eq!(kept[0].2, None, "as a comment, not an answer");
    assert_eq!(f.server_says(task, UNSURE).await, 1);

    f.model_reads("accept", 0.6);
    let result = f.answer(task, "I suppose so, maybe").await;
    assert_eq!(result["split"], "unclear", "below 0.8 is unclear: {result}");
    f.assert_still_open(task, pin).await;
    assert_eq!(f.server_says(task, UNSURE).await, 1, "asked only once");

    let key = f.key(task).await;
    f.person("accept_split", json!({"task": key}))
        .await
        .unwrap();
    f.assert_accepted(task).await;
}

/// Done when 4: with no model, or one that fails or is too slow, a typed
/// answer does neither and points at the buttons.
#[tokio::test]
async fn without_a_model_a_typed_answer_does_neither() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let pin = f.pinned_id(task).await;
    let result = f.answer(task, "yes").await;
    assert_eq!(result["split"], "unclear", "{result}");
    assert_eq!(result["note"], NOTHING_READS, "{result}");
    f.assert_still_open(task, pin).await;
    assert_eq!(f.server_says(task, NOTHING_READS).await, 1);

    let g = fixture().await;
    g.connect_model().await;
    let (task, _) = g.proposed().await;
    let pin = g.pinned_id(task).await;
    g.fake.lock().unwrap().fails_with = Some(500);
    g.answer(task, "yes").await;
    g.assert_still_open(task, pin).await;
    assert_eq!(g.server_says(task, NOTHING_READS).await, 1);

    let h = fixture().await;
    h.connect_model().await;
    let (task, _) = h.proposed().await;
    let pin = h.pinned_id(task).await;
    h.model_reads("accept", 0.99);
    h.fake.lock().unwrap().delay_ms = 3_000;
    h.answer(task, "yes").await;
    h.assert_still_open(task, pin).await;
    assert_eq!(h.server_says(task, NOTHING_READS).await, 1);
}

/// Done when 4 and 9: typed `reject_split` and the `reject_split` tool reject
/// with no model; a missing reason reads as one sentence.
#[tokio::test]
async fn reject_split_rejects_with_or_without_a_reason() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let key = f.key(task).await;
    let result = f
        .person(
            "reject_split",
            json!({"task": key, "reason": "Keep it whole."}),
        )
        .await
        .unwrap();
    assert_eq!(result["key"], key.as_str(), "{result}");
    assert_eq!(
        f.proposals(task).await,
        [("dismissed".into(), Some("Keep it whole.".into()), true)]
    );
    let refused = f
        .person("reject_split", json!({"task": key}))
        .await
        .unwrap_err();
    assert!(refused.contains("no split is proposed for"), "{refused}");

    let g = fixture().await;
    let (task, _) = g.proposed().await;
    let key = g.key(task).await;
    g.person("reject_split", json!({"task": key}))
        .await
        .unwrap();
    let input = g.input(g.planning_run(task).await).await;
    let read = input["blocked_answer"]["answer"]
        .as_str()
        .unwrap_or_default();
    assert!(read.ends_with(NO_REASON), "{input}");

    let h = fixture().await;
    let (task, _) = h.proposed().await;
    let result = h.answer(task, "reject_split").await;
    assert_eq!(result["split"], "rejected", "{result}");
    assert!(h.proposals(task).await[0].2, "rejected by a person");
    assert!(h.sub_tasks(task).await.is_empty());
}

/// Done when 5 and 4, the server side of the card: the proposal is readable
/// while the task waits on it, and both buttons work with no model.
#[tokio::test]
async fn graphql_shows_the_proposal_and_its_buttons_decide_it() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let data = f
        .gql(format!(
            r#"{{ issue(id: "{task}") {{ splitProposal {{ id reason proposedBy createdAt keeps replaces askedAgain readsAnswers
                subTasks {{ position title plan repository after }} }} }} }}"#
        ))
        .await
        .unwrap();
    let proposal = &data["issue"]["splitProposal"];
    assert_eq!(proposal["reason"], "The parts ship apart.", "{data}");
    assert_eq!(proposal["readsAnswers"], false, "{data}");
    assert_eq!(proposal["askedAgain"], false, "{data}");
    assert_eq!(proposal["subTasks"][0]["position"], 1, "{data}");
    assert_eq!(proposal["subTasks"][0]["title"], "Add the column", "{data}");
    assert_eq!(proposal["subTasks"][1]["repository"], "docs", "{data}");

    let data = f
        .gql(format!(
            r#"mutation {{ acceptSplit(issueId: "{task}") {{ status subTasks {{ title }} }} }}"#
        ))
        .await
        .unwrap();
    assert_eq!(data["acceptSplit"]["status"], "todo", "{data}");
    f.assert_accepted(task).await;
    let data = f
        .gql(format!(
            r#"{{ issue(id: "{task}") {{ splitProposal {{ id }} }} }}"#
        ))
        .await
        .unwrap();
    assert!(data["issue"]["splitProposal"].is_null(), "{data}");

    let g = fixture().await;
    g.connect_model().await;
    let (task, _) = g.proposed().await;
    let data = g
        .gql(format!(
            r#"{{ issue(id: "{task}") {{ splitProposal {{ readsAnswers }} }} }}"#
        ))
        .await
        .unwrap();
    assert_eq!(data["issue"]["splitProposal"]["readsAnswers"], true);
    g.gql(format!(
        r#"mutation {{ rejectSplit(issueId: "{task}", reason: "Too many parts.") {{ status }} }}"#
    ))
    .await
    .unwrap();
    assert_eq!(
        g.proposals(task).await,
        [("dismissed".into(), Some("Too many parts.".into()), true)]
    );
    assert_eq!(g.split_questions_asked(), 0, "a button is not read");
}

/// Done when 6: Lumi's `accept_split` and `reject_split`, applied by the
/// person, decide the split.
#[tokio::test]
async fn lumi_actions_accept_or_reject_the_split() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let key = f.key(task).await;
    f.lumi_applies("accept_split", json!({"issue": key}))
        .await
        .unwrap();
    f.assert_accepted(task).await;

    let g = fixture().await;
    let (task, _) = g.proposed().await;
    let key = g.key(task).await;
    g.lumi_applies(
        "reject_split",
        json!({"issue": key, "reason": "Do the docs first."}),
    )
    .await
    .unwrap();
    assert_eq!(
        g.proposals(task).await,
        [("dismissed".into(), Some("Do the docs first.".into()), true)]
    );
}

/// Done when 7: the question says what is proposed and why, names no tool
/// and does not mention Lumi or that answering rejects.
#[tokio::test]
async fn the_question_names_no_tool_and_no_lumi() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let pin = f.pinned_id(task).await.unwrap();
    let (question,): (String,) = sqlx::query_as("select body from comments where id = ?")
        .bind(pin)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert!(question.contains("Add the column"), "{question}");
    assert!(
        question.contains("Why: The parts ship apart."),
        "{question}"
    );
    assert!(
        question.ends_with("You can accept this split, reject it, or say what should change."),
        "{question}"
    );
    for banned in ["accept_split", "reject_split", "Lumi", "rejects"] {
        assert!(!question.contains(banned), "{banned:?} in {question}");
    }
}

/// Done when 8: after a person rejects a split, the same split is not posted
/// again; the agent's question asks what should be different.
#[tokio::test]
async fn the_same_split_after_a_rejection_is_not_posted_again() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let key = f.key(task).await;
    f.person(
        "reject_split",
        json!({"task": key, "reason": "One pull request."}),
    )
    .await
    .unwrap();

    let (_, result) = f.turn_proposes(task, two_parts()).await;

    let warning = result["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("One pull request."), "{result}");
    assert_eq!(f.proposals(task).await.len(), 1, "no second proposal");
    assert_eq!(f.status(task).await, "blocked");
    let pin = f.pinned_id(task).await.expect("a question is pinned");
    let (body, author): (String, String) =
        sqlx::query_as("select body, author_type from comments where id = ?")
            .bind(pin)
            .fetch_one(&f.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(author, "agent");
    assert_eq!(
        body,
        "This is the same split that was rejected (\"One pull request.\"). What should be different? Say what to change, or that the task should stay one task."
    );
    let answered = f.answer(task, "Keep it whole, then.").await;
    assert!(
        answered.get("split").is_none(),
        "an ordinary answer: {answered}"
    );
    let input = f.input(f.planning_run(task).await).await;
    assert!(input["blocked_answer"]["answer"]
        .as_str()
        .is_some_and(|answer| answer.contains("Keep it whole, then.")));
}

/// Same titles with changed plans are filed, with a warning to the agent.
#[tokio::test]
async fn a_changed_split_after_a_rejection_is_filed_with_a_warning() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    let key = f.key(task).await;
    f.person(
        "reject_split",
        json!({"task": key, "reason": "Say more in each plan."}),
    )
    .await
    .unwrap();
    let mut changed = two_parts();
    changed[0]["plan"] = json!("## Column\n\nAdd it, nullable, with a default.\n");

    let (_, result) = f.turn_proposes(task, changed).await;

    assert!(result["warning"].is_string(), "{result}");
    let proposals = f.proposals(task).await;
    assert_eq!(proposals.len(), 2);
    assert_eq!(proposals[1], ("open".into(), None, false));
}

/// A proposal that was set aside, not rejected by a person, does not stop
/// the same split coming again.
#[tokio::test]
async fn a_split_set_aside_without_a_rejection_may_come_again() {
    let f = fixture().await;
    let (task, _) = f.proposed().await;
    f.engine.move_to(task, IssueStatus::Todo).await.unwrap();

    let (_, result) = f.turn_proposes(task, two_parts()).await;

    assert!(result.get("warning").is_none(), "{result}");
    let proposals = f.proposals(task).await;
    assert!(
        proposals.iter().all(|(_, _, rejected)| !rejected),
        "{proposals:?}"
    );
    assert_eq!(proposals.last().unwrap().0, "open", "{proposals:?}");
}
