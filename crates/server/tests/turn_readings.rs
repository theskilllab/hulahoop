//! Acceptance tests for "the decision model reads how a turn ended and
//! whether a person is needed" (see the task's plan).
//!
//! The contract these tests fix:
//! - Every turn that succeeds with a closing message is read: one request,
//!   two rows, `turn_ending` and `needs_person`, each with the turn's own
//!   result as `marker` (`done`, `approved`, `changes_requested`, `question`,
//!   `none`).
//! - `ending` answers `done`, `handing_over`, `asking_a_person`,
//!   `could_not_do`, `approved`, `changes_requested`; `needs_person` is a
//!   choice of four answers that let the work go on (`nothing`, `a_warning`,
//!   `unverified`, `for_later`) and four that stop it (`an_answer`,
//!   `an_overrule`, `a_secret`, `access`).
//! - A work turn recorded `done` that would go on to the next agent waits for
//!   a person instead only when the agent cannot go on without one, or made a
//!   choice it says the person may want to overrule. Weighed in order, at 0.7
//!   or more: a stopping need; else the ending `could_not_do`; else the
//!   ending `asking_a_person`, unless the need is surely one that lets the
//!   work go on. A caveat (a warning, something unverified, something for a
//!   person later) does not stop. A stop is a pinned server note tied to the
//!   run, naming the model, its confidence and which of the two reasons it
//!   read, and Blocked. Its row is `used`.
//! - Below 0.7, with an error, a timeout or no model, the turn ends as today.
//! - A review, a filed question or a parked turn is read and never stopped.
//! - Answering a stop runs the same agent from the stopped turn's head; that
//!   turn is never stopped by a reading.
//! - `pass_turn` (person tool) and `passTurn` (GraphQL) send a stopped task
//!   on as if it had not been stopped; `Issue.stoppedTurn` shows the stop.

use chrono::{Duration, Utc};
use hulahoop_core::IssueStatus;
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::decision;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::{AgentService, IssueService, RunService};
use hulahoop_server::tasks::NewIssue;
use hulahoop_server::{auth, gql};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::time;
use turn_endings::{
    ASKS, COULD_NOT_PLAN, LEFT_FOR_A_PERSON, NOT_TRIED, OVERRULE, PLANNED, UNVERIFIED, WARNING,
};
use uuid::Uuid;

#[allow(dead_code)]
#[path = "fixtures/turn_endings.rs"]
mod turn_endings;

const SERVER_TOKEN: &str = "server-token-for-tests";
const DECISION_KEY: &str = "sk-or-turn-readings";
const NOT_WAITING: &str = "this task is not waiting on a reading of a turn";

/// The Architect plans in To do (and chooses a repository there); the
/// Developer works and the Reviewer judges in In progress.
const WORKFLOW: &str = "# Workflows\n\nTurns: 8\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: @Architect\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: To do\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// What the fake Decisions API answers to each question key, and what it was
/// asked.
#[derive(Default)]
struct Fake {
    answers: Value,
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
        let (answers, fails_with, delay_ms) = {
            let mut fake = fake.lock().unwrap();
            fake.asked.push(body.clone());
            (fake.answers.clone(), fake.fails_with, fake.delay_ms)
        };
        if delay_ms > 0 {
            time::sleep(StdDuration::from_millis(delay_ms)).await;
        }
        if let Some(status) = fails_with {
            let error = json!({"error": {"message": "upstream is down"}});
            return (StatusCode::from_u16(status).unwrap(), Json(error));
        }
        let mut out = Map::new();
        for key in body["questions"].as_object().unwrap().keys() {
            let reading = match key.as_str() {
                "greeting" => json!({"type": "noul", "noul": 0.99}),
                other => answers
                    .get(other)
                    .cloned()
                    .unwrap_or(json!({"type": "refusal"})),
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

/// A choice answer: `winner` at `probability`.
fn choice(winner: &str, probability: f64) -> Value {
    json!({"type": "choice", "choice": winner,
        "probabilities": {winner: probability, "other": 1.0 - probability},
        "confidence": probability})
}

/// The model's reading of a closing message.
fn reads(ending: &str, ending_p: f64, needs: &str, needs_p: f64) -> Value {
    json!({"ending": choice(ending, ending_p), "needs_person": choice(needs, needs_p)})
}

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    shop: Uuid,
    api: Uuid,
    architect: Uuid,
    developer: Uuid,
    reviewer: Uuid,
    fake: Arc<Mutex<Fake>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Project Shop (`SHP`) with repositories `api` and `docs`, an Architect, a
/// Developer and a Reviewer, and a fake decision model that is not connected
/// yet.
async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-turn-readings-{}", Uuid::now_v7()));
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
    let (architect, developer, reviewer) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [
        (architect, "Architect"),
        (developer, "Developer"),
        (reviewer, "Reviewer"),
    ] {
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
        api: repos[0],
        architect,
        developer,
        reviewer,
        fake,
    }
}

/// A Developer's closing message and the change it committed.
fn built(message: &str) -> Value {
    json!({
        "status": "succeeded",
        "body": message,
        "commit": "0123456789abcdef0123456789abcdef01234567",
        "changed_paths": ["src/parser.rs"],
        "diff": "diff --git a/src/parser.rs b/src/parser.rs\n--- a/src/parser.rs\n+++ b/src/parser.rs\n@@ -1 +1 @@\n-old\n+new\n",
    })
}

const COULD_NOT: &str = "I could not build the parser: the grammar file the task names is not in the repository, so nothing here works yet.";
const NEEDS_SECRET: &str = "The parser is in, but the integration test needs the vendor's API key, which I do not have. Please add it.";
const FINISHED: &str = "Added the parser and its tests; everything the task asks for is in.";

impl Fixture {
    async fn connect_model(&self) {
        self.engine
            .set_agent_key(decision::ENTRY, DECISION_KEY)
            .await
            .unwrap();
        self.fake.lock().unwrap().asked.clear();
    }

    fn model_reads(&self, answers: Value) {
        self.fake.lock().unwrap().answers = answers;
    }

    fn times_asked(&self) -> usize {
        self.fake
            .lock()
            .unwrap()
            .asked
            .iter()
            .filter(|body| body["questions"].get("ending").is_some())
            .count()
    }

    /// A task in `api`, moved to In progress: the Developer's turn is queued.
    async fn in_progress(&self) -> (Uuid, Uuid) {
        let task = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                repo_id: Some(self.api),
                title: "Parse dates".into(),
                body: "Parse ISO dates.".into(),
                ..NewIssue::default()
            })
            .await
            .unwrap()
            .id;
        self.engine
            .move_to(task, IssueStatus::InProgress)
            .await
            .unwrap();
        let run = self.live_run(task).await.expect("the Developer's turn");
        assert_eq!(self.agent_of(run).await, self.developer);
        (task, run)
    }

    async fn agent_of(&self, run: Uuid) -> Uuid {
        RunService::new(&self.engine.db)
            .get(run)
            .await
            .unwrap()
            .agent_id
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
        Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    async fn agent_calls(&self, run: Uuid, tool: &str, arguments: Value) {
        let token = self.run_token(run).await;
        self.call(&token, tool, arguments)
            .await
            .unwrap_or_else(|refusal| panic!("{tool} was refused: {refusal}"));
    }

    async fn person(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let token = self.person_token().await;
        self.call(&token, tool, arguments).await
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
        assert_eq!(res.status(), 200, "{}", res.text().await.unwrap());
    }

    /// The turn records `verdict` and ends with `completion`.
    async fn ends(&self, run: Uuid, verdict: &str, completion: Value) {
        self.agent_calls(run, "record_verdict", json!({"verdict": verdict}))
            .await;
        self.complete(run, completion).await;
    }

    /// `(kind, answer, probability, marker, used, error)` of each decision on
    /// a run, oldest first.
    async fn decisions(&self, run: Uuid) -> Vec<Row> {
        sqlx::query_as("select kind, answer, probability, marker, used, error from decisions where run_id = ? order by created_at, rowid")
            .bind(run).fetch_all(&self.engine.db.pool).await.unwrap()
    }

    /// `(body, run_id)` of the task's pinned comment when the server wrote it.
    async fn server_pin(&self, task: Uuid) -> Option<(String, Option<Uuid>)> {
        sqlx::query_as("select c.body, c.run_id from issues i join comments c on c.id = i.pinned_comment_id where i.id = ? and c.author_type = 'server'")
            .bind(task).fetch_optional(&self.engine.db.pool).await.unwrap()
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

    /// The task went on as it does with no model: the Reviewer's turn is
    /// queued and nothing is pinned by the server.
    async fn assert_moved_on(&self, task: Uuid) {
        assert_eq!(self.status(task).await, "in_progress");
        let next = self.live_run(task).await.expect("the next agent's turn");
        assert_eq!(self.agent_of(next).await, self.reviewer);
        assert_eq!(self.server_pin(task).await, None);
    }

    /// The task was stopped on `run`: Blocked, a pinned server note tied to
    /// the run that says each of `says`, no next turn, and exactly one
    /// decision row on the run is `used`. Returns the note.
    async fn assert_stopped(&self, task: Uuid, run: Uuid, says: &[&str]) -> String {
        assert_eq!(self.status(task).await, "blocked");
        assert!(self.live_run(task).await.is_none(), "no next turn starts");
        let (note, tied) = self.server_pin(task).await.expect("a pinned server note");
        assert_eq!(tied, Some(run), "the note is tied to the stopped run");
        for words in says {
            assert!(note.contains(words), "{words:?} not in {note:?}");
        }
        let used = self.decisions(run).await.iter().filter(|row| row.4).count();
        assert_eq!(used, 1, "{:?}", self.decisions(run).await);
        note
    }

    /// A Developer turn recorded `done` with `message`, read as `answers`.
    async fn done_turn_read_as(&self, message: &str, answers: Value) -> (Uuid, Uuid) {
        self.connect_model().await;
        self.model_reads(answers);
        let (task, run) = self.in_progress().await;
        self.ends(run, "done", built(message)).await;
        (task, run)
    }
}

type Row = (
    String,
    Option<String>,
    Option<f64>,
    Option<String>,
    bool,
    Option<String>,
);

/// The kinds and markers stored for a run, in order.
fn kinds_and_markers(rows: &[Row]) -> Vec<(String, Option<String>)> {
    rows.iter()
        .map(|row| (row.0.clone(), row.3.clone()))
        .collect()
}

fn both(marker: &str) -> Vec<(String, Option<String>)> {
    vec![
        ("turn_ending".into(), Some(marker.into())),
        ("needs_person".into(), Some(marker.into())),
    ]
}

/// The answers the `needs_person` question offers the model.
fn needs_offered(questions: &Value) -> Vec<String> {
    questions["needs_person"]["criteria"]
        .as_object()
        .map(|criteria| criteria.keys().cloned().collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// T1 and Done when 1: every turn is read and stored beside its marker.
// ---------------------------------------------------------------------------

/// Done when 1 (and the cause of the silence): a turn that recorded `done`
/// was never read. Now it is: both rows, marker `done`, nothing used, and an
/// agreeing reading changes nothing.
#[tokio::test]
async fn a_done_turn_is_read_and_stored_beside_its_marker() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(FINISHED, reads("done", 0.95, "nothing", 0.97))
        .await;

    assert_eq!(f.times_asked(), 1, "one request for both questions");
    let rows = f.decisions(run).await;
    assert_eq!(kinds_and_markers(&rows), both("done"), "{rows:?}");
    assert_eq!(rows[0].1.as_deref(), Some("done"));
    assert_eq!(rows[1].1.as_deref(), Some("nothing"));
    assert!(
        rows.iter().all(|row| !row.4),
        "an agreeing reading is not used"
    );
    f.assert_moved_on(task).await;
}

/// The questions asked: `could_not_do` is an ending, and `needs_person` is a
/// choice of eight answers, four that let the work go on and four that stop
/// it. The retired `a_decision` and `something_else` are not offered.
#[tokio::test]
async fn the_questions_offer_could_not_do_and_what_a_person_must_supply() {
    let f = fixture().await;
    f.done_turn_read_as(FINISHED, reads("done", 0.95, "nothing", 0.97))
        .await;

    let asked = f.fake.lock().unwrap().asked.clone();
    let questions = &asked.last().expect("the model was asked about the turn")["questions"];
    let ending = questions["ending"].to_string();
    for answer in [
        "done",
        "handing_over",
        "asking_a_person",
        "could_not_do",
        "approved",
        "changes_requested",
    ] {
        assert!(ending.contains(answer), "{answer} not offered: {ending}");
    }
    assert_eq!(questions["needs_person"]["type"], "choice", "{questions}");
    let mut offered = needs_offered(questions);
    offered.sort();
    let mut expected = [
        "nothing",
        "a_warning",
        "unverified",
        "for_later",
        "an_answer",
        "an_overrule",
        "a_secret",
        "access",
    ];
    expected.sort();
    assert_eq!(offered, expected, "{questions}");
    for retired in ["a_decision", "something_else"] {
        assert!(!offered.contains(&retired.to_string()), "{retired} offered");
    }
}

/// A review is read and stored with its verdict as the marker.
#[tokio::test]
async fn a_review_is_read_with_its_verdict_as_the_marker() {
    for verdict in ["approved", "changes_requested"] {
        let f = fixture().await;
        let (task, building) = f
            .done_turn_read_as(FINISHED, reads("done", 0.95, "nothing", 0.97))
            .await;
        let review = f.live_run(task).await.expect("the Reviewer's turn");
        assert_ne!(review, building);
        f.model_reads(reads(verdict, 0.95, "nothing", 0.97));

        f.ends(
            review,
            verdict,
            json!({"status": "succeeded", "body": "Judged the parser."}),
        )
        .await;

        let rows = f.decisions(review).await;
        assert_eq!(kinds_and_markers(&rows), both(verdict), "{rows:?}");
    }
}

/// A turn that filed a question is read with marker `question`; it already
/// waits on a person and is never stopped by the reading.
#[tokio::test]
async fn a_filed_question_is_read_with_marker_question() {
    let f = fixture().await;
    f.connect_model().await;
    f.model_reads(reads("asking_a_person", 0.97, "an_answer", 0.97));
    let (task, run) = f.in_progress().await;
    f.agent_calls(
        run,
        "ask_question",
        json!({"question": "Reject or clamp dates before 1970?"}),
    )
    .await;
    f.complete(run, built(ASKS)).await;

    let rows = f.decisions(run).await;
    assert_eq!(kinds_and_markers(&rows), both("question"), "{rows:?}");
    assert!(rows.iter().all(|row| !row.4));
    assert_eq!(f.status(task).await, "blocked");
    assert_eq!(
        f.server_pin(task).await,
        None,
        "the agent's question is pinned"
    );
}

/// A turn that recorded nothing is read with marker `none`.
#[tokio::test]
async fn a_parked_turn_is_read_with_marker_none() {
    let f = fixture().await;
    f.connect_model().await;
    f.model_reads(reads("asking_a_person", 0.93, "an_answer", 0.93));
    let (task, run) = f.in_progress().await;
    f.complete(run, built(ASKS)).await;

    let rows = f.decisions(run).await;
    assert_eq!(kinds_and_markers(&rows), both("none"), "{rows:?}");
    assert_eq!(rows[1].1.as_deref(), Some("an_answer"));
    assert!(rows.iter().all(|row| !row.4), "a parked turn only suggests");
    assert_eq!(f.status(task).await, "blocked");
}

// ---------------------------------------------------------------------------
// T2: a sure reading stops a `done` turn.
// ---------------------------------------------------------------------------

/// Done when 2: a closing message that asks something, with no question
/// filed, goes to a person, naming the model and its confidence.
#[tokio::test]
async fn a_done_turn_that_asks_in_prose_goes_to_a_person() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(ASKS, reads("asking_a_person", 0.75, "nothing", 0.6))
        .await;

    let note = f
        .assert_stopped(
            task,
            run,
            &[
                "Jev",
                "Developer",
                "unable to go on until you answer",
                "(0.75)",
            ],
        )
        .await;
    assert!(note.contains("recorded as done"), "{note}");
    let rows = f.decisions(run).await;
    let used: Vec<&Row> = rows.iter().filter(|row| row.4).collect();
    assert_eq!(used[0].0, "turn_ending");
    assert_eq!(used[0].1.as_deref(), Some("asking_a_person"));
}

/// Done when 3: a closing message that says the work could not be done, on a
/// turn marked done, stops the task from moving on.
#[tokio::test]
async fn a_done_turn_that_says_it_could_not_do_the_work_goes_to_a_person() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(COULD_NOT, reads("could_not_do", 0.9, "nothing", 0.6))
        .await;

    f.assert_stopped(
        task,
        run,
        &["Jev", "Developer", "could not be done", "(0.90)"],
    )
    .await;
}

/// `needs_person`: a turn that needs a secret is stopped and says so in plain
/// words, even when the ending reads as done.
#[tokio::test]
async fn a_done_turn_that_needs_a_secret_goes_to_a_person() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(NEEDS_SECRET, reads("done", 0.9, "a_secret", 0.8))
        .await;

    f.assert_stopped(task, run, &["Jev", "a secret, key or sign-in", "(0.80)"])
        .await;
    let rows = f.decisions(run).await;
    let used: Vec<&Row> = rows.iter().filter(|row| row.4).collect();
    assert_eq!(used[0].0, "needs_person");
}

/// Done when 4: just under the stop threshold, each reading leaves the turn
/// as it is today; what the model said is still kept.
#[tokio::test]
async fn an_unsure_reading_lets_the_turn_move_on() {
    for answers in [
        reads("asking_a_person", 0.69, "nothing", 0.9),
        reads("could_not_do", 0.69, "nothing", 0.9),
        reads("done", 0.9, "a_secret", 0.69),
    ] {
        let f = fixture().await;
        let (task, run) = f.done_turn_read_as(ASKS, answers.clone()).await;

        f.assert_moved_on(task).await;
        let rows = f.decisions(run).await;
        assert_eq!(rows.len(), 2, "{answers}: {rows:?}");
        assert!(rows.iter().all(|row| !row.4), "{answers}: {rows:?}");
    }
}

/// Done when 4: with no decision model connected, a `done` turn moves on;
/// nothing is asked, stored or pinned.
#[tokio::test]
async fn with_no_model_a_done_turn_moves_on_as_today() {
    let f = fixture().await;
    let (task, run) = f.in_progress().await;
    f.ends(run, "done", built(ASKS)).await;

    assert!(f.fake.lock().unwrap().asked.is_empty());
    assert!(f.decisions(run).await.is_empty());
    f.assert_moved_on(task).await;
}

/// Done when 4: a model that errors or does not answer in time is one error
/// row, and the turn moves on.
#[tokio::test]
async fn a_model_that_fails_or_is_too_slow_lets_the_turn_move_on() {
    for (fails_with, delay_ms) in [(Some(503), 0), (None, 60_000)] {
        let f = fixture().await;
        f.connect_model().await;
        f.model_reads(reads("asking_a_person", 0.99, "an_answer", 0.99));
        {
            let mut fake = f.fake.lock().unwrap();
            fake.fails_with = fails_with;
            fake.delay_ms = delay_ms;
        }
        let (task, run) = f.in_progress().await;
        f.ends(run, "done", built(ASKS)).await;

        let rows = f.decisions(run).await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].1.is_none() && rows[0].5.is_some(), "{rows:?}");
        f.assert_moved_on(task).await;
    }
}

/// A review is never stopped by a reading: an approval read as asking a
/// person is recorded and the task advances as today.
#[tokio::test]
async fn an_approval_is_never_stopped_by_a_reading() {
    let f = fixture().await;
    let (task, _) = f
        .done_turn_read_as(FINISHED, reads("done", 0.95, "nothing", 0.97))
        .await;
    let review = f.live_run(task).await.expect("the Reviewer's turn");
    f.model_reads(reads("asking_a_person", 0.95, "an_answer", 0.95));

    f.ends(
        review,
        "approved",
        json!({"status": "succeeded", "body": "Looks right. Should we also log rejected dates?"}),
    )
    .await;

    assert_eq!(f.status(task).await, "in_review");
    assert_eq!(f.server_pin(task).await, None);
    assert!(f.decisions(review).await.iter().all(|row| !row.4));
}

/// Answering a stop runs the same agent again from the stopped turn's head,
/// and that turn is not stopped by a reading (one stop per answer).
#[tokio::test]
async fn answering_a_stop_runs_the_agent_from_its_head_and_is_not_stopped_again() {
    let f = fixture().await;
    let (task, stopped) = f
        .done_turn_read_as(ASKS, reads("asking_a_person", 0.95, "an_answer", 0.95))
        .await;
    f.assert_stopped(task, stopped, &["unable to go on without an answer"])
        .await;
    let key = f.key(task).await;

    f.person(
        "answer_question",
        json!({"task": key, "answer": "Clamp them."}),
    )
    .await
    .unwrap_or_else(|refusal| panic!("the answer was refused: {refusal}"));

    let again = f.live_run(task).await.expect("the agent runs again");
    let runs = RunService::new(&f.engine.db);
    let (old, new) = (
        runs.get(stopped).await.unwrap(),
        runs.get(again).await.unwrap(),
    );
    assert_eq!(new.agent_id, f.developer);
    assert_eq!(
        new.parent_run_id,
        Some(stopped),
        "it starts from the stopped turn"
    );
    let head = old
        .head_bookmark
        .clone()
        .expect("the stopped turn published");
    assert_eq!(new.base_bookmark, head);

    f.ends(again, "done", built(ASKS)).await;

    f.assert_moved_on(task).await;
    let rows = f.decisions(again).await;
    assert_eq!(rows.len(), 2, "still read and stored: {rows:?}");
    assert!(rows.iter().all(|row| !row.4));
}

/// A turn that chose a repository and was then stopped keeps its choice.
#[tokio::test]
async fn a_stopped_turn_that_chose_a_repository_has_it_applied() {
    let f = fixture().await;
    f.connect_model().await;
    f.model_reads(reads("asking_a_person", 0.9, "an_answer", 0.9));
    let task = f
        .engine
        .create_issue(NewIssue {
            workspace_id: Some(f.workspace),
            project_id: Some(f.shop),
            title: "Document the date parser".into(),
            body: "Say which dates are accepted.".into(),
            ..NewIssue::default()
        })
        .await
        .unwrap()
        .id;
    sqlx::query("update issues set repo_id = null where id = ?")
        .bind(task)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    f.engine.move_to(task, IssueStatus::Todo).await.unwrap();
    let planning = f.live_run(task).await.expect("a planning turn");
    assert_eq!(f.agent_of(planning).await, f.architect);
    f.agent_calls(
        planning,
        "choose_repository",
        json!({"repository": "docs", "reason": "It is documentation."}),
    )
    .await;
    f.ends(
        planning,
        "done",
        json!({"status": "succeeded", "body": "Planned it. Which date formats must it accept?",
            "plan": "# Plan\n\nDo it.\n"}),
    )
    .await;

    f.assert_stopped(task, planning, &["unable to go on without an answer"])
        .await;
    let repo: Option<String> = sqlx::query_scalar(
        "select r.name from issues i join repos r on r.id = i.repo_id where i.id = ?",
    )
    .bind(task)
    .fetch_optional(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(repo.as_deref(), Some("docs"));
}

// ---------------------------------------------------------------------------
// The five closing messages of 2026-12-10, and a plain question.
// ---------------------------------------------------------------------------

impl Fixture {
    /// The `needs_person` answers offered in the last request.
    fn needs_asked(&self) -> Vec<String> {
        let asked = self.fake.lock().unwrap().asked.clone();
        let last = asked
            .iter()
            .rfind(|body| body["questions"].get("ending").is_some())
            .expect("the model was asked about the turn");
        needs_offered(&last["questions"])
    }

    /// A caveat let the turn go on: `need` is an answer the question offers
    /// (so the canned reading is one the model could give), the task went on
    /// to the Reviewer, and both rows are kept with neither used.
    async fn assert_caveat_went_on(&self, task: Uuid, run: Uuid, need: &str) {
        let offered = self.needs_asked();
        assert!(
            offered.contains(&need.to_string()),
            "{need} is not offered: {offered:?}"
        );
        self.assert_moved_on(task).await;
        let rows = self.decisions(run).await;
        assert_eq!(kinds_and_markers(&rows), both("done"), "{rows:?}");
        assert_eq!(rows[1].1.as_deref(), Some(need), "{rows:?}");
        assert!(rows.iter().all(|row| !row.4), "{rows:?}");
    }
}

/// Done when 1 and 3, HUL-195: a choice the agent says the person may want
/// to overrule stops the turn even though the ending reads as handing over,
/// and the note names that reason.
#[tokio::test]
async fn a_choice_to_overrule_stops() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(OVERRULE, reads("handing_over", 0.61, "an_overrule", 0.78))
        .await;

    let offered = f.needs_asked();
    assert!(offered.contains(&"an_overrule".to_string()), "{offered:?}");
    f.assert_stopped(
        task,
        run,
        &[
            "Jev",
            "Developer",
            "having made a choice you may want to overrule",
            "(0.78)",
        ],
    )
    .await;
    let rows = f.decisions(run).await;
    let used: Vec<&Row> = rows.iter().filter(|row| row.4).collect();
    assert_eq!(used[0].0, "needs_person");
    assert_eq!(used[0].1.as_deref(), Some("an_overrule"));
}

/// Done when 1, HUL-190: a warning about the diff limit does not stop.
#[tokio::test]
async fn a_warning_does_not_stop() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(WARNING, reads("handing_over", 0.44, "a_warning", 0.74))
        .await;

    f.assert_caveat_went_on(task, run, "a_warning").await;
}

/// Done when 1, HUL-193 (Architect): something the agent could not confirm
/// and passes to the next agent does not stop.
#[tokio::test]
async fn an_unverified_point_does_not_stop() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(UNVERIFIED, reads("handing_over", 0.87, "unverified", 0.88))
        .await;

    f.assert_caveat_went_on(task, run, "unverified").await;
}

/// Done when 1, HUL-193 (Developer): "nobody tried it in the app" does not
/// stop, even with the ending read as asking a person at 0.71, because the
/// need question is sure it is only something for a person later.
#[tokio::test]
async fn nobody_tried_it_in_the_app_does_not_stop() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(NOT_TRIED, reads("asking_a_person", 0.71, "for_later", 0.91))
        .await;

    f.assert_caveat_went_on(task, run, "for_later").await;
}

/// Done when 1, HUL-192: a change outside the repository, left for a person
/// to make later, does not stop.
#[tokio::test]
async fn work_left_for_a_person_later_does_not_stop() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(LEFT_FOR_A_PERSON, reads("done", 0.39, "for_later", 0.76))
        .await;

    f.assert_caveat_went_on(task, run, "for_later").await;
}

/// Done when 2 and 3: a plain question still stops when only the need
/// question reads it, and the note says the agent cannot go on.
#[tokio::test]
async fn a_plain_question_stops_on_the_need() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(ASKS, reads("done", 0.9, "an_answer", 0.8))
        .await;

    let offered = f.needs_asked();
    assert!(offered.contains(&"an_answer".to_string()), "{offered:?}");
    f.assert_stopped(
        task,
        run,
        &["Jev", "unable to go on without an answer", "(0.80)"],
    )
    .await;
    let rows = f.decisions(run).await;
    let used: Vec<&Row> = rows.iter().filter(|row| row.4).collect();
    assert_eq!(used[0].0, "needs_person");
    assert_eq!(used[0].1.as_deref(), Some("an_answer"));
}

// ---------------------------------------------------------------------------
// D9 and D10: passing the turn, and what is shown.
// ---------------------------------------------------------------------------

/// `pass_turn`: a person passes a wrongly stopped turn and the task goes on
/// to the next agent, as if it had not been stopped.
#[tokio::test]
async fn passing_a_stopped_turn_starts_the_next_agent() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(FINISHED, reads("asking_a_person", 0.8, "nothing", 0.6))
        .await;
    f.assert_stopped(task, run, &["unable to go on until you answer"])
        .await;
    let key = f.key(task).await;

    f.person("pass_turn", json!({"task": key}))
        .await
        .unwrap_or_else(|refusal| panic!("pass_turn was refused: {refusal}"));

    assert_eq!(f.status(task).await, "in_progress");
    let next = f.live_run(task).await.expect("the next agent's turn");
    assert_eq!(f.agent_of(next).await, f.reviewer);
    let passed: i64 = sqlx::query_scalar(
        "select count(*) from comments where issue_id = ? and author_type = 'human' and body = 'Passed: the turn was finished.' and answers_comment_id is not null",
    )
    .bind(task)
    .fetch_one(&f.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(passed, 1, "the pass answers the note");
    let pinned: Option<Uuid> = IssueService::new(&f.engine.db)
        .get(task)
        .await
        .unwrap()
        .pinned_comment_id;
    assert_eq!(pinned, None);
}

/// `pass_turn` is refused on a task that is not waiting on a reading: not
/// blocked, blocked by a failed run, or blocked on an agent's question.
#[tokio::test]
async fn passing_is_refused_unless_a_reading_stopped_the_turn() {
    let f = fixture().await;

    let (moving, _) = f.in_progress().await;
    let key = f.key(moving).await;
    let refused = f.person("pass_turn", json!({"task": key})).await;
    assert!(
        refused.as_ref().is_err_and(|r| r.contains(NOT_WAITING)),
        "{refused:?}"
    );

    let (failed, run) = f.in_progress().await;
    f.complete(
        run,
        json!({"status": "failed", "error": "the agent exited with Some(1)."}),
    )
    .await;
    assert_eq!(f.status(failed).await, "blocked");
    let key = f.key(failed).await;
    let refused = f.person("pass_turn", json!({"task": key})).await;
    assert!(
        refused.as_ref().is_err_and(|r| r.contains(NOT_WAITING)),
        "{refused:?}"
    );

    let (asked, run) = f.in_progress().await;
    f.agent_calls(run, "ask_question", json!({"question": "Clamp or reject?"}))
        .await;
    f.complete(run, built(ASKS)).await;
    assert_eq!(f.status(asked).await, "blocked");
    let key = f.key(asked).await;
    let refused = f.person("pass_turn", json!({"task": key})).await;
    assert!(
        refused.as_ref().is_err_and(|r| r.contains(NOT_WAITING)),
        "{refused:?}"
    );
    assert_eq!(
        f.status(asked).await,
        "blocked",
        "a refusal changes nothing"
    );
}

/// Done when 5 and D10: `Issue.stoppedTurn` names the model, its confidence
/// and the reading; `passTurn` is the app's override and calls the same
/// method as the tool.
#[tokio::test]
async fn the_stop_is_shown_and_passed_through_graphql() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(COULD_NOT, reads("could_not_do", 0.93, "nothing", 0.9))
        .await;
    let query = format!(
        r#"{{ issue(id: "{task}") {{ stoppedTurn {{ runId agent reader probability read }} }} }}"#
    );

    let shown = f.gql(query.clone()).await.expect("stoppedTurn is served");
    let stopped = &shown["issue"]["stoppedTurn"];
    assert_eq!(stopped["runId"], run.to_string(), "{shown}");
    assert_eq!(stopped["agent"], "Developer");
    assert_eq!(stopped["reader"], "Jev");
    assert_eq!(stopped["probability"], 0.93);
    assert!(
        stopped["read"]
            .as_str()
            .unwrap_or_default()
            .contains("could not be done"),
        "{shown}"
    );

    let passed = f
        .gql(format!(
            r#"mutation {{ passTurn(issueId: "{task}") {{ id status }} }}"#
        ))
        .await
        .expect("passTurn");
    assert_eq!(passed["passTurn"]["status"], "in_progress", "{passed}");
    let next = f.live_run(task).await.expect("the next agent's turn");
    assert_eq!(f.agent_of(next).await, f.reviewer);
    let after = f.gql(query).await.unwrap();
    assert_eq!(after["issue"]["stoppedTurn"], Value::Null, "{after}");
}

/// `stoppedTurn` is null on a task blocked for any other reason, and with no
/// model connected nothing shows a reading.
#[tokio::test]
async fn no_stopped_turn_is_shown_without_a_stop() {
    let f = fixture().await;
    let (task, run) = f.in_progress().await;
    f.complete(
        run,
        json!({"status": "failed", "error": "the agent exited with Some(1)."}),
    )
    .await;
    assert_eq!(f.status(task).await, "blocked");

    let shown = f
        .gql(format!(
            r#"{{ issue(id: "{task}") {{ stoppedTurn {{ runId }} }} }}"#
        ))
        .await
        .expect("stoppedTurn is served");
    assert_eq!(shown["issue"]["stoppedTurn"], Value::Null, "{shown}");
}

// ---------------------------------------------------------------------------
// The stopped-turn card's buttons: who "Continue" hands the task to.
// ---------------------------------------------------------------------------

/// `stoppedTurn.nextAgent` names whom the workflow gives the turn after the
/// stopped agent, and passing the turn starts exactly that agent. The note's
/// closing sentence names both actions with the same names.
#[tokio::test]
async fn the_next_agent_shown_is_the_one_passing_starts() {
    let f = fixture().await;
    let (task, run) = f
        .done_turn_read_as(FINISHED, reads("asking_a_person", 0.8, "nothing", 0.6))
        .await;
    let note = f.assert_stopped(task, run, &[]).await;
    assert!(
        note.ends_with(
            "Send an answer to Developer to give it another turn with your answer, or continue to Reviewer if the turn was finished."
        ),
        "{note}"
    );

    let shown = f
        .gql(format!(
            r#"{{ issue(id: "{task}") {{ stoppedTurn {{ agent nextAgent }} }} }}"#
        ))
        .await
        .expect("stoppedTurn.nextAgent is served");
    let stopped = &shown["issue"]["stoppedTurn"];
    assert_eq!(stopped["agent"], "Developer", "{shown}");
    let named = stopped["nextAgent"]
        .as_str()
        .unwrap_or_else(|| panic!("a next agent is named: {shown}"))
        .to_string();
    assert_eq!(named, "Reviewer");

    f.gql(format!(
        r#"mutation {{ passTurn(issueId: "{task}") {{ id }} }}"#
    ))
    .await
    .expect("passTurn");
    let next = f.live_run(task).await.expect("the next agent's turn");
    let started: String = sqlx::query_scalar("select name from agents where id = ?")
        .bind(f.agent_of(next).await)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(started, named, "Continue starts the agent it names");
}

/// A stop on the last turn before the task goes to a person (In review is
/// human here) names no next agent, and the note says only "continue".
#[tokio::test]
async fn a_stop_before_a_person_names_no_next_agent() {
    let f = fixture().await;
    let (task, _) = f
        .done_turn_read_as(FINISHED, reads("done", 0.95, "nothing", 0.97))
        .await;
    let review = f.live_run(task).await.expect("the Reviewer's turn");
    assert_eq!(f.agent_of(review).await, f.reviewer);
    f.model_reads(reads("asking_a_person", 0.9, "an_answer", 0.9));
    f.ends(review, "done", built(ASKS)).await;
    let note = f.assert_stopped(task, review, &[]).await;
    assert!(
        note.ends_with(
            "Send an answer to Reviewer to give it another turn with your answer, or continue if the turn was finished."
        ),
        "{note}"
    );

    let shown = f
        .gql(format!(
            r#"{{ issue(id: "{task}") {{ stoppedTurn {{ agent nextAgent }} }} }}"#
        ))
        .await
        .expect("stoppedTurn.nextAgent is served");
    let stopped = &shown["issue"]["stoppedTurn"];
    assert_eq!(stopped["agent"], "Reviewer", "{shown}");
    assert_eq!(stopped["nextAgent"], Value::Null, "{shown}");
}

// ---------------------------------------------------------------------------
// The ending question is told what the turn was for and what it produced.
// ---------------------------------------------------------------------------

/// The Architect's instructions: a heading, then the paragraph that says what
/// its turn is for.
const ARCHITECT_MD: &str = "# Architect\n\nYou are the **Architect**. You write the plan in `plan.md`; you build nothing.\n\n## Rules\n\n- Decide, do not code.\n";

/// What the ending question is told of the Architect's turn.
const ARCHITECT_PURPOSE: &str = "The agent's instructions say what its turn is for: \"You are the Architect. You write the plan in plan.md; you build nothing.\"";

impl Fixture {
    /// A task in `api`, moved to To do with the Architect's instructions set:
    /// the Architect's planning turn is queued.
    async fn planning(&self) -> (Uuid, Uuid) {
        AgentService::new(&self.engine.db)
            .set_instructions(self.architect, ARCHITECT_MD)
            .await
            .unwrap();
        let task = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                repo_id: Some(self.api),
                title: "Plan the date parser".into(),
                body: "Say how ISO dates are parsed.".into(),
                ..NewIssue::default()
            })
            .await
            .unwrap()
            .id;
        self.engine.move_to(task, IssueStatus::Todo).await.unwrap();
        let run = self.live_run(task).await.expect("the Architect's turn");
        assert_eq!(self.agent_of(run).await, self.architect);
        (task, run)
    }

    /// The `ending` instructions of the last request about a turn.
    fn ending_asked(&self) -> String {
        let asked = self.fake.lock().unwrap().asked.clone();
        let last = asked
            .iter()
            .rfind(|body| body["questions"].get("ending").is_some())
            .expect("the model was asked about the turn");
        last["questions"]["ending"]["instructions"]
            .as_str()
            .expect("the ending question has instructions")
            .to_string()
    }
}

/// A planning turn closes with a plan and no changed files.
fn planned(message: &str) -> Value {
    json!({"status": "succeeded", "body": message, "plan": "# Plan\n\nParse with chrono.\n"})
}

/// HUL-223: a planning turn that stored its plan and changed no files is
/// told what it was for and that it left a plan, and goes on.
#[tokio::test]
async fn a_planning_turn_is_told_its_purpose_and_that_it_left_a_plan() {
    let f = fixture().await;
    f.connect_model().await;
    f.model_reads(reads("done", 0.9, "for_later", 0.62));
    let (task, run) = f.planning().await;
    f.ends(run, "done", planned(PLANNED)).await;

    let ending = f.ending_asked();
    assert!(ending.contains(ARCHITECT_PURPOSE), "{ending}");
    assert!(
        ending
            .contains("The turn changed no files and left a plan, which is stored with the task."),
        "{ending}"
    );
    assert!(
        !ending.contains("Rules"),
        "only the first paragraph: {ending}"
    );
    assert_eq!(f.status(task).await, "in_progress");
    assert_eq!(f.server_pin(task).await, None);
}

/// A building turn says how many files it changed; its agent has no
/// instructions, so no purpose is said.
#[tokio::test]
async fn a_building_turn_is_told_the_files_it_changed() {
    let f = fixture().await;
    f.done_turn_read_as(FINISHED, reads("done", 0.95, "nothing", 0.97))
        .await;

    let ending = f.ending_asked();
    assert!(ending.contains("The turn changed 1 file(s)."), "{ending}");
    assert!(!ending.contains("left a plan"), "{ending}");
    assert!(!ending.contains("instructions say"), "{ending}");
}

/// A planning turn that says it could not write its plan, read as a sure
/// `could_not_do`, still goes to a person.
#[tokio::test]
async fn a_planning_turn_that_could_not_plan_goes_to_a_person() {
    let f = fixture().await;
    f.connect_model().await;
    f.model_reads(reads("could_not_do", 0.85, "nothing", 0.9));
    let (task, run) = f.planning().await;
    f.ends(
        run,
        "done",
        json!({"status": "succeeded", "body": COULD_NOT_PLAN}),
    )
    .await;

    let ending = f.ending_asked();
    assert!(ending.contains(ARCHITECT_PURPOSE), "{ending}");
    assert!(
        ending.contains("The turn changed no files. How did the turn end?"),
        "{ending}"
    );
    f.assert_stopped(task, run, &["Architect", "could not be done", "(0.85)"])
        .await;
}

/// With no decision model a planning turn moves on and nothing is read.
#[tokio::test]
async fn with_no_model_a_planning_turn_moves_on() {
    let f = fixture().await;
    let (task, run) = f.planning().await;
    f.ends(run, "done", planned(PLANNED)).await;

    assert_eq!(f.status(task).await, "in_progress");
    let next = f.live_run(task).await.expect("the Developer's turn");
    assert_eq!(f.agent_of(next).await, f.developer);
    assert_eq!(f.server_pin(task).await, None);
    assert!(f.decisions(run).await.is_empty());
}
