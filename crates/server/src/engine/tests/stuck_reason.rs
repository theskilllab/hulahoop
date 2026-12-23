//! A stuck task says why in plain words: the decision model's reading of a
//! failed run, woven into the pinned failure note.
//!
//! What these tests fix (the task's plan, D1–D8 and D12–D13):
//! - The model is asked three closed questions (`stuck_cause`, `stuck_line`,
//!   `stuck_action`) about the error, the setup log and the run's output.
//! - When cause and line are both sure, the note's opening holds Hulahoop's
//!   sentence and the chosen line is quoted under the error's first line.
//! - Unsure, absent, failing or slow: the note is today's, byte for byte.
//! - Every secret the server stores is redacted from what is sent.
//! - The reading is kept and never acted on.

use super::repo_less::{fixture, task};
use super::{Engine, RunCompletion};
use crate::decision;
use crate::engine::failed_turn::{failure_note, Ended};
use crate::model::Run;
use crate::services::decisions::Decision;
use crate::services::{DecisionService, IssueService, RunService};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::{routing, Json, Router};
use chrono::{Duration, Utc};
use hulahoop_core::SETUP_FAILURE_OPENING;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use std::time::Instant;
use tokio::net::TcpListener;
use tokio::time;
use uuid::Uuid;

/// The decision model's key. Long enough that the redactor treats it as a
/// secret, and placed in the run's output by the redaction tests.
const KEY: &str = "sk-or-v1-stuck-reading-4f1c9a7e2b6d8c3a5e0f1b7d9c2a4e6f";

/// An invented setup log with the shape of the one that stopped HUL-150: a
/// rebase left `Cargo.lock` conflicted, and `cargo fetch` then failed on it.
const SETUP_LOG: &str = include_str!("fixtures/setup_conflict.log");

/// The line the reading must quote from that log.
const CONFLICT_LINE: &str = "CONFLICT (content): Merge conflict in Cargo.lock";

/// What the fake Decisions API answers to the three questions, and what it
/// was asked.
#[derive(Default)]
struct Fake {
    /// `stuck_cause`'s answer and probability.
    cause: Option<(String, f64)>,
    /// `stuck_line` answered with the offered option whose text contains
    /// this, so a test proves the right line was offered.
    line_with: Option<(String, f64)>,
    /// `stuck_line` answered with this key, offered or not.
    line_key: Option<(String, f64)>,
    /// `stuck_action`'s answer and probability.
    action: Option<(String, f64)>,
    fails_with: Option<u16>,
    delay_ms: u64,
    /// Every request body, in order.
    asked: Vec<Value>,
}

fn choice(winner: &str, probability: f64) -> Value {
    json!({
        "type": "choice",
        "choice": winner,
        "probabilities": { winner: probability },
        "confidence": probability
    })
}

/// The key of the offered `stuck_line` option whose text contains `word`.
fn offered_line(question: &Value, word: &str) -> Option<String> {
    question["criteria"]
        .as_object()?
        .iter()
        .find(|(_, text)| text.as_str().is_some_and(|text| text.contains(word)))
        .map(|(key, _)| key.clone())
}

fn answer(fake: &Fake, key: &str, question: &Value) -> Value {
    let refusal = json!({ "type": "refusal" });
    match key {
        // Connecting a model checks it answers this.
        "greeting" => Some(json!({ "type": "noul", "noul": 0.99 })),
        "stuck_cause" => fake.cause.as_ref().map(|(c, p)| choice(c, *p)),
        "stuck_line" => match (&fake.line_key, &fake.line_with) {
            (Some((line, p)), _) => Some(choice(line, *p)),
            (None, Some((word, p))) => offered_line(question, word).map(|line| choice(&line, *p)),
            (None, None) => None,
        },
        "stuck_action" => fake.action.as_ref().map(|(a, p)| choice(a, *p)),
        _ => None,
    }
    .unwrap_or(refusal)
}

async fn decide(
    State(fake): State<Arc<Mutex<Fake>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let authorized = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {KEY}"));
    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "message": "no auth" } })),
        );
    }
    let (fails_with, delay_ms) = {
        let mut fake = fake.lock().unwrap();
        fake.asked.push(body.clone());
        (fake.fails_with, fake.delay_ms)
    };
    if delay_ms > 0 {
        time::sleep(StdDuration::from_millis(delay_ms)).await;
    }
    if let Some(status) = fails_with {
        return (
            StatusCode::from_u16(status).unwrap(),
            Json(json!({ "error": { "message": "upstream is down" } })),
        );
    }
    let mut out = Map::new();
    {
        let fake = fake.lock().unwrap();
        for (key, question) in body["questions"].as_object().unwrap() {
            out.insert(key.clone(), answer(&fake, key, question));
        }
    }
    (
        StatusCode::OK,
        Json(json!({
            "id": "gen-stuck-1",
            "model": body["model"],
            "answers": out,
            "usage": { "input_tokens": 900, "output_tokens": 0, "cost": 0.00003 }
        })),
    )
}

async fn decisions_api(fake: Arc<Mutex<Fake>>) -> String {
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

/// A task in progress with the Developer's run started, and a fake
/// Decisions API the engine points at. No decision model is connected.
struct Stage {
    directory: PathBuf,
    engine: Engine,
    fake: Arc<Mutex<Fake>>,
    issue: Uuid,
    run: Run,
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn stage(tag: &str) -> Stage {
    let (directory, mut engine, workspace, developer) = fixture(&format!("stuck-{tag}")).await;
    let fake = Arc::new(Mutex::new(Fake::default()));
    engine.decision_api = decisions_api(fake.clone()).await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    Stage {
        directory,
        engine,
        fake,
        issue,
        run,
    }
}

impl Stage {
    async fn connect(&self) {
        self.engine
            .set_agent_key(decision::ENTRY, KEY)
            .await
            .unwrap();
        self.fake.lock().unwrap().asked.clear();
    }

    /// The fake answers surely: the cause, the line holding `word`, resume.
    fn sure(&self, cause: &str, word: &str) {
        let mut fake = self.fake.lock().unwrap();
        fake.cause = Some((cause.to_string(), 0.95));
        fake.line_with = Some((word.to_string(), 0.91));
        fake.action = Some(("resume".to_string(), 0.9));
    }

    fn artifacts(&self) -> PathBuf {
        PathBuf::from(&self.run.artifact_dir)
    }

    fn write_setup_log(&self, log: &str) {
        fs::create_dir_all(self.artifacts()).unwrap();
        fs::write(self.artifacts().join("setup.log"), log).unwrap();
    }

    async fn fail(&self, error: &str) -> Run {
        let completion: RunCompletion =
            serde_json::from_value(json!({ "status": "failed", "error": error })).unwrap();
        self.engine
            .complete_run(self.run.id, completion)
            .await
            .unwrap()
    }

    /// Fails the run as the runner reports a failed setup: with its kind.
    async fn fail_setup(&self) -> Run {
        let completion: RunCompletion = serde_json::from_value(
            json!({ "status": "failed", "error": setup_error(), "stop_kind": "setup" }),
        )
        .unwrap();
        self.engine
            .complete_run(self.run.id, completion)
            .await
            .unwrap()
    }

    /// The pinned note's body and the run it is tied to.
    async fn pinned(&self) -> (String, Option<Uuid>) {
        let issue = IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap();
        let id = issue.pinned_comment_id.expect("a note is pinned");
        sqlx::query_as("select body, run_id from comments where id = ?")
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// Today's note for the run as it now stands.
    async fn todays_note(&self) -> String {
        let run = RunService::new(&self.engine.db)
            .get(self.run.id)
            .await
            .unwrap();
        failure_note("Developer", &run, Ended::default(), None, None)
    }

    async fn decisions(&self) -> Vec<Decision> {
        DecisionService::new(&self.engine.db)
            .of_run(self.run.id)
            .await
            .unwrap()
    }

    /// The requests that asked the three stuck questions.
    fn stuck_requests(&self) -> Vec<Value> {
        self.fake
            .lock()
            .unwrap()
            .asked
            .iter()
            .filter(|body| body["questions"].get("stuck_cause").is_some())
            .cloned()
            .collect()
    }

    /// How many `run_readings` rows the run has.
    async fn readings(&self) -> i64 {
        sqlx::query_scalar("select count(*) from run_readings where run_id = ?")
            .bind(self.run.id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// The stored reading's cause, quote and where the quote is from.
    async fn reading(&self) -> (String, String, String) {
        sqlx::query_as("select cause, quote, quote_from from run_readings where run_id = ?")
            .bind(self.run.id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn status(&self) -> String {
        IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap()
            .status
    }
}

/// The reason the runner gives for a failed setup: the opening, then the
/// last lines of the setup's output.
fn setup_error() -> String {
    let tail: Vec<&str> = SETUP_LOG.lines().rev().take(4).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    format!(
        "{SETUP_FAILURE_OPENING} `just setup` failed with exit code 101.\n{}",
        tail.join("\n")
    )
}

/// The one note: the reading's cause in the opening, the conflict line under
/// the error's first line, no rule, and the `resume` action left to the
/// closing Resume sentence, which already says it.
fn assert_one_note(note: &str) {
    assert!(
        note.starts_with(
            "**Developer's run failed:** a file was left in a version-control conflict \
             (as Jev reads it, 0.91).\n\n> "
        ),
        "the note opens with the reading, lower of cause and line:\n{note}"
    );
    let pointer = note
        .find("\n\nIt points at this line of the setup log:\n\n")
        .unwrap_or_else(|| panic!("no pointer to the setup log:\n{note}"));
    let line = note
        .find(&format!("\n> {CONFLICT_LINE}\n"))
        .unwrap_or_else(|| panic!("the conflict line is not quoted:\n{note}"));
    assert!(pointer < line, "{note}");
    assert!(
        !note.contains("Resume the task to run the turn again."),
        "{note}"
    );
    assert!(!note.contains("---"), "no rule:\n{note}");
    assert!(
        note.ends_with("Resume runs Developer again; the run's output is in its log."),
        "{note}"
    );
}

// --- Done when 1: the reason and the quoted line ----------------------------

/// A failed setup whose log holds a conflicted `Cargo.lock`: the pinned note
/// opens with the reading and quotes the conflict line. The line was offered
/// to the model as one of its options.
#[tokio::test]
async fn a_failed_setup_note_begins_with_the_reason_and_the_conflict_line() {
    let stage = stage("setup").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.write_setup_log(SETUP_LOG);

    stage.fail_setup().await;

    let (note, tied) = stage.pinned().await;
    assert_eq!(tied, Some(stage.run.id));
    assert_one_note(&note);
    let asked = stage.stuck_requests();
    assert_eq!(asked.len(), 1, "one request carries the three questions");
    let questions = &asked[0]["questions"];
    for key in ["stuck_cause", "stuck_line", "stuck_action"] {
        assert_eq!(questions[key]["type"], "choice", "{key}: {questions}");
    }
    assert!(offered_line(&questions["stuck_line"], CONFLICT_LINE).is_some());
    assert!(questions["stuck_line"]["criteria"].get("none").is_some());
    assert_eq!(
        stage.reading().await,
        (
            "conflict".to_string(),
            CONFLICT_LINE.to_string(),
            "setup_log".to_string()
        )
    );
}

/// HUL-150's case: the runner stopped heartbeating, so the run was declared
/// dead with nothing but that sentence as its error, while the cause sat in
/// its setup log. Handed to a person, it gets the same note.
#[tokio::test]
async fn a_run_declared_dead_gets_the_reason_from_its_setup_log() {
    let stage = stage("dead").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.write_setup_log(SETUP_LOG);
    let silent = Utc::now() - Duration::seconds(hulahoop_core::HEARTBEAT_DEAD_SECS + 60);
    sqlx::query("update runs set status = 'running', last_heartbeat_at = ? where id = ?")
        .bind(silent.to_rfc3339())
        .bind(stage.run.id)
        .execute(&stage.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(stage.engine.reap_dead_runs().await.unwrap().len(), 1);

    stage
        .engine
        .hand_failure_to_person(stage.run.id, Ended::default())
        .await
        .unwrap();

    let (note, _) = stage.pinned().await;
    assert!(
        note.contains("the runner stopped heartbeating"),
        "today's reason is still there:\n{note}"
    );
    assert_one_note(&note);
}

// --- Done when 5: nothing acts on it ----------------------------------------

/// The three answers are kept, none is marked used, the task is blocked as
/// without a model and no run is started; handing the same run over again
/// asks nothing and reuses the reading.
#[tokio::test]
async fn the_reading_is_kept_and_nothing_acts_on_it() {
    let stage = stage("kept").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.write_setup_log(SETUP_LOG);

    stage.fail_setup().await;

    let decisions = stage.decisions().await;
    let mut kinds: Vec<&str> = decisions
        .iter()
        .map(|decision| decision.kind.as_str())
        .filter(|kind| kind.starts_with("stuck_"))
        .collect();
    kinds.sort();
    assert_eq!(kinds, ["stuck_action", "stuck_cause", "stuck_line"]);
    assert!(
        decisions
            .iter()
            .filter(|decision| decision.kind.starts_with("stuck_"))
            .all(|decision| !decision.used),
        "Hulahoop does not act on a stuck reading"
    );
    assert_eq!(stage.status().await, "blocked");
    let runs: i64 = sqlx::query_scalar("select count(*) from runs where issue_id = ?")
        .bind(stage.issue)
        .fetch_one(&stage.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(runs, 1, "no run is started from the reading");
    assert_eq!(stage.readings().await, 1);

    // Moved back so it can be handed over once more.
    stage.engine.resume_issue(stage.issue, "").await.unwrap();
    stage
        .engine
        .hand_failure_to_person(stage.run.id, Ended::default())
        .await
        .ok();
    assert_eq!(stage.stuck_requests().len(), 1, "a run is read once");
    assert_eq!(stage.readings().await, 1);
}

// --- Done when 2: unsure or absent leaves the note as today -----------------

/// Fails the run with the setup log in place and checks the note is today's
/// note byte for byte, with no reading stored.
async fn assert_note_as_today(stage: &Stage) {
    stage.write_setup_log(SETUP_LOG);
    stage.fail_setup().await;
    let (note, tied) = stage.pinned().await;
    assert_eq!(tied, Some(stage.run.id));
    assert_eq!(note, stage.todays_note().await);
    assert_eq!(stage.readings().await, 0);
    assert_eq!(stage.status().await, "blocked");
}

#[tokio::test]
async fn with_no_model_connected_the_note_is_as_today() {
    let stage = stage("none").await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    assert_note_as_today(&stage).await;
    assert!(stage.fake.lock().unwrap().asked.is_empty());
}

#[tokio::test]
async fn an_unsure_cause_leaves_the_note_as_today() {
    let stage = stage("unsure-cause").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.fake.lock().unwrap().cause = Some(("conflict".to_string(), 0.6));
    assert_note_as_today(&stage).await;
    assert_eq!(stage.stuck_requests().len(), 1, "the model was asked");
}

#[tokio::test]
async fn an_unsure_line_leaves_the_note_as_today() {
    let stage = stage("unsure-line").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.fake.lock().unwrap().line_with = Some(("Merge conflict in Cargo.lock".to_string(), 0.6));
    assert_note_as_today(&stage).await;
    assert_eq!(stage.stuck_requests().len(), 1, "the model was asked");
}

#[tokio::test]
async fn no_line_chosen_leaves_the_note_as_today() {
    let stage = stage("line-none").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.fake.lock().unwrap().line_key = Some(("none".to_string(), 0.97));
    assert_note_as_today(&stage).await;
    assert_eq!(stage.stuck_requests().len(), 1, "the model was asked");
}

#[tokio::test]
async fn a_line_that_was_not_offered_leaves_the_note_as_today() {
    let stage = stage("line-unknown").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.fake.lock().unwrap().line_key = Some(("s99".to_string(), 0.97));
    assert_note_as_today(&stage).await;
    assert_eq!(stage.stuck_requests().len(), 1, "the model was asked");
}

#[tokio::test]
async fn a_model_that_answers_an_error_leaves_the_note_as_today() {
    let stage = stage("error").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.fake.lock().unwrap().fails_with = Some(500);
    assert_note_as_today(&stage).await;
    assert_eq!(stage.stuck_requests().len(), 1, "the model was asked");
}

#[tokio::test]
async fn a_model_that_is_too_slow_leaves_the_note_as_today() {
    let mut stage = stage("slow").await;
    stage.connect().await;
    stage.engine.decision_timeout = StdDuration::from_millis(150);
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    // The delay dwarfs the bound, so a slow machine's own work cannot fail
    // the test; only waiting for the answer can.
    stage.fake.lock().unwrap().delay_ms = 60_000;
    let started = Instant::now();
    assert_note_as_today(&stage).await;
    assert!(started.elapsed() < StdDuration::from_secs(30));
    assert_eq!(stage.stuck_requests().len(), 1, "the model was asked");
}

/// A sure cause and line with an unsure action: the reading is shown without
/// an action sentence.
#[tokio::test]
async fn an_unsure_action_is_left_out_of_the_reading() {
    let stage = stage("unsure-action").await;
    stage.connect().await;
    stage.sure("conflict", "Merge conflict in Cargo.lock");
    stage.fake.lock().unwrap().action = Some(("resume".to_string(), 0.5));
    stage.write_setup_log(SETUP_LOG);

    stage.fail_setup().await;

    let (note, _) = stage.pinned().await;
    assert!(
        note.starts_with("**Developer's run failed:** a file was left"),
        "{note}"
    );
    assert!(note.contains(&format!("> {CONFLICT_LINE}")), "{note}");
    assert!(
        !note.contains("Resume the task to run the turn again."),
        "{note}"
    );
    let action: Option<String> =
        sqlx::query_scalar("select action from run_readings where run_id = ?")
            .bind(stage.run.id)
            .fetch_one(&stage.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(action, None);
}

// --- Done when 3: no secret reaches the model -------------------------------

fn write_run_log(dir: &Path, text: &str) {
    fs::create_dir_all(dir).unwrap();
    let line = json!({ "type": "message", "text": text }).to_string();
    fs::write(dir.join("agent.jsonl"), format!("{line}\n")).unwrap();
}

/// Asserts the stuck request holds no `KEY` and shows `[redacted]`, and the
/// stored quote holds no `KEY` either.
async fn assert_key_not_sent(stage: &Stage) {
    let asked = stage.stuck_requests();
    assert_eq!(asked.len(), 1, "the model was asked");
    let sent = asked[0].to_string();
    assert!(
        !sent.contains(KEY),
        "the key was sent to the model:\n{sent}"
    );
    assert!(sent.contains("[redacted]"), "{sent}");
    let (_, quote, _) = stage.reading().await;
    assert!(!quote.contains(KEY), "{quote}");
    assert!(quote.contains("[redacted]"), "{quote}");
}

/// The decision model's own key, stored as a connector secret, printed in
/// the setup log and in the error's output, is not in what is sent.
#[tokio::test]
async fn a_key_in_the_setup_log_and_the_error_is_not_sent() {
    let stage = stage("redact-setup").await;
    stage.connect().await;
    stage.sure("auth", "Authorization: Bearer");
    let log = format!("$ just setup\ncurl -H 'Authorization: Bearer {KEY}' https://example.test\nHTTP 401 Unauthorized\n");
    stage.write_setup_log(&log);

    stage
        .fail(&format!(
            "{SETUP_FAILURE_OPENING} `just setup` failed with exit code 1.\nretrying with token={KEY}\nHTTP 401 Unauthorized"
        ))
        .await;

    assert_key_not_sent(&stage).await;
}

/// An error with nothing after its first line: the run's log is the output,
/// and a key in it is not sent either.
#[tokio::test]
async fn a_key_in_the_run_log_is_not_sent() {
    let stage = stage("redact-log").await;
    stage.connect().await;
    stage.sure("auth", "Authorization: Bearer");
    write_run_log(
        &stage.artifacts(),
        &format!("calling the API with Authorization: Bearer {KEY}"),
    );

    stage.fail("the agent exited with Some(1).").await;

    assert_key_not_sent(&stage).await;
}
