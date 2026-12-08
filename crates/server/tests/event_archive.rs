//! Acceptance tests for "Run events do not fill the database: old runs'
//! events are kept outside it or dropped" (see the task's plan).
//!
//! The contract these tests fix, from the plan:
//! - Migration `0060` adds `runs.events_archived_at` (nullable text). A run is
//!   archived when it is set.
//! - `hulahoop_core::EVENT_ARCHIVE_GRACE_SECS: i64 = 600`.
//! - `Engine::archive_step(cutoff: DateTime<Utc>) -> anyhow::Result<Option<Uuid>>`
//!   moves the oldest ended run whose end is before `cutoff` and returns its
//!   id; `None` when no run is left to move. A run is moved by writing
//!   `<artifact_dir>/events.jsonl.gz` (gzip, one line per event in `seq`
//!   order: `{"id","seq","kind","payload","created_at"}`, `payload` the stored
//!   text as a string), marking it, deleting its rows, and replacing
//!   `agent.jsonl` with `agent.jsonl.gz`.
//! - `Engine::finish_interrupted() -> anyhow::Result<_>` deletes the rows
//!   left behind by a marked run.
//! - `Engine::reclaim(min_free_bytes: u64) -> anyhow::Result<bool>`: `VACUUM`
//!   and a WAL truncate, only when no run is left to move, the free pages are
//!   at least `min_free_bytes` and at least the pages in use; `true` when it
//!   ran.
//! - `RunService::append_event` adds nothing to an archived run and is `Ok`.
//! - `Run.transcript`, `runEvents` and `Run.log` answer the same wherever the
//!   events and the log are.
//! - Opening the database keeps at most three backup copies over 256 MB.

use async_graphql::Request;
use chrono::{DateTime, Duration, Utc};
use flate2::read::GzDecoder;
use hulahoop_core::{contract, EVENT_ARCHIVE_GRACE_SECS};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use hulahoop_server::services::RunService;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-event-archive-tests";

const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## In review\n\nUsers: human\n\nNext: Done\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// The prompt a run records, with what a careless encoder would break.
const PROMPT: &str =
    "Fix the \"total\" — keep it in step.\nSecond line: ünïcödé, 日本語, emoji 🎈.";

const TRANSCRIPT_FIELDS: &str =
    "lastSeq live entries { seq kind text tool input output toolId isError }";
const EVENT_FIELDS: &str = "id runId seq kind payload createdAt";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    repo: Uuid,
    developer: Uuid,
    reviewer: Uuid,
    task: Uuid,
    /// A second task, for a second live run: a task has at most one.
    other_task: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// How a seeded run stands.
struct Seed {
    status: &'static str,
    /// Minutes before now the run ended (or, for a live run, started).
    ended_ago: i64,
    /// `stdout` events after the `prompt` event; every tenth is also
    /// followed by a `stderr` event.
    lines: usize,
}

const OLD: Seed = Seed {
    status: "succeeded",
    ended_ago: 24 * 60,
    lines: 20,
};

fn cutoff() -> DateTime<Utc> {
    Utc::now() - Duration::seconds(EVENT_ARCHIVE_GRACE_SECS)
}

/// A line of agent output, as the claude harness prints it.
fn agent_line(n: usize) -> String {
    json!({"type": "assistant", "message": {"id": format!("m{n}"), "content": [
        {"type": "text", "text": format!("Step {n}: \"quoted\", ünïcödé\nand a second line")}
    ]}})
    .to_string()
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-event-archive-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let then = Utc::now() - Duration::days(3);
    let (project, repo, task, other_task) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let (developer, reviewer) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Shop','SHP',?)")
        .bind(project).bind(workspace).bind(then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, created_at, onboarded_at) values (?,?,'shop','/srv/shop','main','1',?,'2026-01-01T00:00:00Z')")
        .bind(repo).bind(project).bind(then)
        .execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'',?)")
            .bind(id).bind(repo).bind(then)
            .execute(&db.pool).await.unwrap();
    }
    let engine = Arc::new(Engine::new(db));
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    // Inserted after the workflow, so no turn starts on its own.
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,?,'SHP-1',1,'Cart total','The total drifts.','in_progress',?,?)")
        .bind(task).bind(workspace).bind(project).bind(repo).bind(then).bind(then)
        .execute(&engine.db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,?,'SHP-2',2,'Cart badge','','backlog',?,?)")
        .bind(other_task).bind(workspace).bind(project).bind(repo).bind(then).bind(then)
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
        repo,
        developer,
        reviewer,
        task,
        other_task,
    }
}

impl Fixture {
    fn artifact_dir(&self, run: Uuid) -> PathBuf {
        self.dir.join("runs").join(run.to_string())
    }

    /// A Developer run in the state `seed` gives, with its events recorded
    /// as the runner records them and its `agent.jsonl` written.
    async fn run(&self, seed: Seed) -> Uuid {
        self.run_on(self.task, seed).await
    }

    async fn run_on(&self, task: Uuid, seed: Seed) -> Uuid {
        let run = Uuid::now_v7();
        self.insert_run_on(task, run, self.developer, &seed, &self.artifact_dir(run))
            .await;
        self.record(run, &seed).await;
        run
    }

    async fn insert_run(&self, run: Uuid, agent: Uuid, seed: &Seed, dir: &Path) {
        self.insert_run_on(self.task, run, agent, seed, dir).await;
    }

    async fn insert_run_on(&self, task: Uuid, run: Uuid, agent: Uuid, seed: &Seed, dir: &Path) {
        let ended = Utc::now() - Duration::minutes(seed.ended_ago);
        let live = matches!(seed.status, "queued" | "running");
        let finished = (!live).then(|| ended.to_rfc3339());
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at, finished_at) values (?,?,?,?,1,'main','prompt',?,?,'opencode-go/model-x',?,?,?)")
            .bind(run).bind(task).bind(self.repo).bind(agent)
            .bind(dir.to_string_lossy().to_string()).bind(seed.status)
            .bind(ended - Duration::minutes(5)).bind(ended - Duration::minutes(5)).bind(finished)
            .execute(&self.engine.db.pool).await.unwrap();
    }

    async fn record(&self, run: Uuid, seed: &Seed) {
        let dir = PathBuf::from(
            RunService::new(&self.engine.db)
                .get(run)
                .await
                .unwrap()
                .artifact_dir,
        );
        let _ = fs::create_dir_all(&dir);
        let runs = RunService::new(&self.engine.db);
        runs.append_event(run, "prompt", &json!({"text": PROMPT}).to_string())
            .await
            .unwrap();
        let mut log = String::new();
        for n in 1..=seed.lines {
            let line = agent_line(n);
            runs.append_event(run, "stdout", &json!({"line": line}).to_string())
                .await
                .unwrap();
            if n % 10 == 0 {
                runs.append_event(
                    run,
                    "stderr",
                    &json!({"line": format!("warning {n}")}).to_string(),
                )
                .await
                .unwrap();
            }
            log.push_str(&line);
            log.push('\n');
        }
        let _ = fs::write(dir.join("agent.jsonl"), log);
    }

    async fn rows(&self, run: Uuid) -> i64 {
        sqlx::query_scalar("select count(*) from run_events where run_id = ?")
            .bind(run)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// `(id, seq, kind, payload, created_at)` as the table stores them.
    async fn stored(&self, run: Uuid) -> Vec<(Uuid, i64, String, String, String)> {
        sqlx::query_as("select id, seq, kind, payload, created_at from run_events where run_id = ? order by seq")
            .bind(run)
            .fetch_all(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn archived_at(&self, run: Uuid) -> Option<String> {
        sqlx::query_scalar("select events_archived_at from runs where id = ?")
            .bind(run)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn gql(&self, query: String) -> Value {
        let owner = self.engine.db.local_user_id().await.unwrap();
        let request = Request::new(query.clone()).data(CurrentUser { id: owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        if let Some(e) = response.errors.first() {
            panic!("{query} failed: {}", e.message);
        }
        response.data.into_json().unwrap()
    }

    /// What the app reads of a run from `after`: its transcript, its log and
    /// its events.
    async fn opened(&self, run: Uuid, after: i64) -> Value {
        self.gql(format!(
            r#"{{ run(id: "{run}") {{ transcript(afterSeq: {after}) {{ {TRANSCRIPT_FIELDS} }} log }}
                 runEvents(runId: "{run}", afterSeq: {after}) {{ {EVENT_FIELDS} }} }}"#
        ))
        .await
    }

    /// Moves runs until none is left.
    async fn archive_all(&self) -> Vec<Uuid> {
        let mut moved = Vec::new();
        while let Some(run) = self.engine.archive_step(cutoff()).await.unwrap() {
            assert!(moved.len() < 1000, "archive_step never ran out of runs");
            moved.push(run);
        }
        moved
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
}

/// The lines of `events.jsonl.gz`, parsed.
fn archive_lines(dir: &Path) -> Vec<Value> {
    let file = File::open(dir.join("events.jsonl.gz")).expect("events.jsonl.gz is written");
    BufReader::new(GzDecoder::new(file))
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect()
}

// Done when 1: after a run ends its events are no longer rows, and opening it
// still shows what happened.
#[tokio::test]
async fn an_ended_run_reads_the_same_from_its_archive_as_from_the_table() {
    let f = fixture().await;
    // Over one page of 500, so paging is exercised on both sides.
    let run = f.run(Seed { lines: 520, ..OLD }).await;
    let stored = f.stored(run).await;
    let pages = [0, 7, 260, 500, 1000];
    let mut before = Vec::new();
    for after in pages {
        before.push(f.opened(run, after).await);
    }
    assert!(
        before[0]["run"]["transcript"]["entries"]
            .as_array()
            .unwrap()
            .len()
            > 100,
        "the fixture shows a transcript: {}",
        before[0]
    );

    assert_eq!(f.engine.archive_step(cutoff()).await.unwrap(), Some(run));

    assert_eq!(f.rows(run).await, 0, "the run's rows left the table");
    assert!(f.archived_at(run).await.is_some(), "the run is marked");
    for (after, expected) in pages.iter().zip(&before) {
        assert_eq!(
            &f.opened(run, *after).await,
            expected,
            "opening the run from seq {after} reads the same after the move"
        );
    }
    let dir = f.artifact_dir(run);
    let lines = archive_lines(&dir);
    let archived: Vec<(Uuid, i64, String, String, String)> = lines
        .iter()
        .map(|line| {
            let field = |name: &str| {
                line[name]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name} is a string in {line}"))
                    .to_string()
            };
            let id = Uuid::parse_str(&field("id")).unwrap();
            (
                id,
                line["seq"].as_i64().unwrap(),
                field("kind"),
                field("payload"),
                field("created_at"),
            )
        })
        .collect();
    assert_eq!(
        archived, stored,
        "the file holds every event as stored, in seq order"
    );
    assert!(dir.join("agent.jsonl.gz").exists(), "the log is compressed");
    assert!(!dir.join("agent.jsonl").exists(), "the plain log is gone");
    assert_eq!(f.engine.archive_step(cutoff()).await.unwrap(), None);
}

#[tokio::test]
async fn an_ended_run_whose_archive_was_deleted_by_hand_still_opens_from_its_log() {
    let f = fixture().await;
    let run = f.run(OLD).await;
    let before = f.opened(run, 0).await;
    f.archive_all().await;
    fs::remove_file(f.artifact_dir(run).join("events.jsonl.gz")).unwrap();

    let after = f.opened(run, 0).await;
    assert_eq!(after["runEvents"], json!([]), "a missing file is no events");
    assert_eq!(
        after["run"]["log"], before["run"]["log"],
        "the log reads from agent.jsonl.gz"
    );
    let texts = |v: &Value| -> Vec<Value> {
        v["run"]["transcript"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "text")
            .map(|e| e["text"].clone())
            .collect()
    };
    assert!(
        !texts(&after).is_empty(),
        "the transcript falls back to the log: {after}"
    );
    assert_eq!(texts(&after), texts(&before));
}

#[tokio::test]
async fn a_run_without_events_gets_no_archive_file() {
    let f = fixture().await;
    let run = Uuid::now_v7();
    let dir = f.artifact_dir(run);
    fs::create_dir_all(&dir).unwrap();
    f.insert_run(run, f.developer, &OLD, &dir).await;

    assert_eq!(f.archive_all().await, vec![run]);
    assert!(f.archived_at(run).await.is_some());
    assert!(!dir.join("events.jsonl.gz").exists());
}

// Done when 2: a run in progress, and one that ended inside the grace period,
// keep streaming to the table.
#[tokio::test]
async fn a_live_or_recent_run_keeps_its_rows_and_takes_new_events() {
    let f = fixture().await;
    let running = f
        .run(Seed {
            status: "running",
            ended_ago: 3 * 60,
            lines: 5,
        })
        .await;
    let queued = f
        .run_on(
            f.other_task,
            Seed {
                status: "queued",
                ended_ago: 3 * 60,
                lines: 1,
            },
        )
        .await;
    let recent = f
        .run(Seed {
            ended_ago: 2,
            ..OLD
        })
        .await;
    let before = f.opened(running, 0).await;

    assert_eq!(f.engine.archive_step(cutoff()).await.unwrap(), None);

    let runs = RunService::new(&f.engine.db);
    for run in [running, queued, recent] {
        let rows = f.rows(run).await;
        assert!(rows > 0);
        assert!(f.archived_at(run).await.is_none());
        runs.append_event(run, "stdout", &json!({"line": agent_line(99)}).to_string())
            .await
            .unwrap();
        assert_eq!(
            f.rows(run).await,
            rows + 1,
            "a live or recent run takes new events"
        );
    }
    let after = f.opened(running, 0).await;
    assert_eq!(after["run"]["transcript"]["live"], true);
    assert!(
        after["run"]["transcript"]["lastSeq"].as_i64()
            > before["run"]["transcript"]["lastSeq"].as_i64(),
        "the live view sees the new line"
    );
}

#[tokio::test]
async fn an_archived_run_refuses_late_events_quietly() {
    let f = fixture().await;
    let run = f.run(OLD).await;
    f.archive_all().await;
    let before = f.opened(run, 0).await;

    RunService::new(&f.engine.db)
        .append_event(run, "stdout", &json!({"line": agent_line(99)}).to_string())
        .await
        .expect("a late event is not an error");

    assert_eq!(f.rows(run).await, 0, "a late event adds no row");
    assert_eq!(f.opened(run, 0).await, before);
}

// Done when 3: on a copy with old events, start-up moves nothing and the
// server answers while the move runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_up_moves_nothing_and_requests_succeed_while_old_runs_move() {
    let f = fixture().await;
    let old = seed_many(&f, 30, 400).await;
    let running = f
        .run(Seed {
            status: "running",
            ended_ago: 60,
            lines: 3,
        })
        .await;
    let total: i64 = sqlx::query_scalar("select count(*) from run_events")
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    f.engine.db.pool.close().await;
    let reopened = Db::open(&f.dir).await.unwrap();
    let after_open: i64 = sqlx::query_scalar("select count(*) from run_events")
        .fetch_one(&reopened.pool)
        .await
        .unwrap();
    assert_eq!(after_open, total, "opening the database moves no row");
    let engine = Arc::new(Engine::new(reopened));

    let watched = old[old.len() - 1];
    let run = RunService::new(&engine.db).get(watched).await.unwrap();
    let expected = engine.run_transcript(&run, 0).await.unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let mover = {
        let (engine, done) = (engine.clone(), done.clone());
        tokio::spawn(async move {
            let mut moved = 0;
            while engine.archive_step(cutoff()).await.unwrap().is_some() {
                moved += 1;
            }
            done.store(true, Ordering::SeqCst);
            moved
        })
    };
    let mut calls = 0;
    while !done.load(Ordering::SeqCst) {
        let runs = RunService::new(&engine.db);
        runs.append_event(
            running,
            "stdout",
            &json!({"line": agent_line(calls)}).to_string(),
        )
        .await
        .unwrap();
        let transcript = engine.run_transcript(&run, 0).await.unwrap();
        assert_eq!(
            transcript, expected,
            "an old run reads the same during the move"
        );
        calls += 1;
    }
    assert_eq!(mover.await.unwrap(), 30);
    assert!(calls > 0, "requests were served while the move ran");
    let left: Vec<Uuid> = sqlx::query_scalar("select distinct run_id from run_events")
        .fetch_all(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(left, vec![running], "only the running run keeps rows");
}

/// `runs` ended runs of `events` events each, inserted the fast way; their
/// ids, oldest first.
async fn seed_many(f: &Fixture, runs: usize, events: usize) -> Vec<Uuid> {
    let mut ids = Vec::new();
    for r in 0..runs {
        let run = Uuid::now_v7();
        let dir = f.artifact_dir(run);
        fs::create_dir_all(&dir).unwrap();
        let seed = Seed {
            ended_ago: 2 * 24 * 60 - r as i64,
            ..OLD
        };
        f.insert_run(run, f.developer, &seed, &dir).await;
        let mut tx = f.engine.db.pool.begin().await.unwrap();
        for seq in 1..=events {
            let payload = json!({"line": agent_line(seq), "pad": "x".repeat(600)}).to_string();
            sqlx::query("insert into run_events (id, run_id, seq, kind, payload, created_at) values (?,?,?,'stdout',?,?)")
                .bind(Uuid::now_v7()).bind(run).bind(seq as i64).bind(payload).bind(Utc::now().to_rfc3339())
                .execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        ids.push(run);
    }
    ids
}

// Done when 4: after the move the database file is smaller, not only emptier.
#[tokio::test]
async fn reclaim_shrinks_the_file_once_nothing_is_left_to_move() {
    let f = fixture().await;
    seed_many(&f, 20, 400).await;
    let file = contract::database_file(&f.dir);

    assert!(
        !f.engine.reclaim(0).await.unwrap(),
        "no vacuum while runs wait to move"
    );
    f.archive_all().await;
    let emptied = on_disk(&file);
    assert!(
        !f.engine.reclaim(u64::MAX).await.unwrap(),
        "no vacuum below the free-space threshold"
    );
    assert_eq!(on_disk(&file), emptied);

    assert!(f.engine.reclaim(0).await.unwrap(), "the vacuum ran");

    let shrunk = on_disk(&file);
    assert!(
        shrunk < emptied / 2,
        "the database and its WAL shrank from {emptied} to {shrunk} bytes"
    );
    let runs: i64 = sqlx::query_scalar("select count(*) from runs")
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(runs, 20, "the vacuum keeps every run");
}

/// The database file and its WAL together: in WAL mode, pages written lately
/// may sit in the WAL rather than the file.
fn on_disk(file: &Path) -> u64 {
    let wal = PathBuf::from(format!("{}-wal", file.display()));
    fs::metadata(file).unwrap().len() + fs::metadata(wal).map(|m| m.len()).unwrap_or(0)
}

// Done when 5: a rework turn, the cost figures and why a run failed answer the
// same before and after for an old run.
#[tokio::test]
async fn rework_input_costs_and_failures_read_the_same_after_the_move() {
    let f = fixture().await;
    let developed = f.run(OLD).await;
    sqlx::query("update runs set status = 'failed', error = 'tests failed: 3 of 40', failure_category = 'tests', summary = 'Recomputed the total.', model_turns = 12, tool_calls = 30, tokens_in = 5000, tokens_out = 700, api_equivalent_usd = 1.25 where id = ?")
        .bind(developed)
        .execute(&f.engine.db.pool).await.unwrap();
    let reviewed = Uuid::now_v7();
    f.insert_run(reviewed, f.reviewer, &OLD, &f.artifact_dir(reviewed))
        .await;
    f.record(reviewed, &OLD).await;
    sqlx::query("update runs set summary = 'The total is still off.' where id = ?")
        .bind(reviewed)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'changes_requested','Removing an item leaves the total.',?)")
        .bind(Uuid::now_v7()).bind(f.task).bind(developed).bind(reviewed).bind(Utc::now() - Duration::hours(20))
        .execute(&f.engine.db.pool).await.unwrap();
    let rework = Uuid::now_v7();
    let live = Seed {
        status: "running",
        ended_ago: 0,
        lines: 0,
    };
    fs::create_dir_all(f.artifact_dir(rework)).unwrap();
    f.insert_run(rework, f.developer, &live, &f.artifact_dir(rework))
        .await;
    sqlx::query("update runs set parent_run_id = ?, attempt = 3 where id = ?")
        .bind(reviewed)
        .bind(rework)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();

    let before = read_what_rework_and_reports_see(&f, rework, [developed, reviewed]).await;
    assert_eq!(before["parent"]["verdict"], "changes_requested", "{before}");

    f.archive_all().await;
    assert_eq!(
        f.rows(developed).await + f.rows(reviewed).await,
        0,
        "both runs moved"
    );

    let after = read_what_rework_and_reports_see(&f, rework, [developed, reviewed]).await;
    assert_eq!(after, before);
}

async fn read_what_rework_and_reports_see(f: &Fixture, rework: Uuid, old: [Uuid; 2]) -> Value {
    f.spec(rework).await;
    let input: Value = serde_json::from_str(
        &fs::read_to_string(f.artifact_dir(rework).join("input.json")).unwrap(),
    )
    .unwrap();
    let runs = RunService::new(&f.engine.db);
    let mut old_runs = Vec::new();
    for run in old {
        old_runs.push(serde_json::to_value(runs.get(run).await.unwrap()).unwrap());
    }
    json!({
        "parent": input["parent"],
        "previous_review": input["previous_review"],
        "sums": serde_json::to_value(runs.sums_of_issue(f.task).await.unwrap()).unwrap(),
        "listed": serde_json::to_value(runs.listed_of_issue(f.task).await.unwrap()).unwrap(),
        "runs": old_runs,
    })
}

// Crash safety, from the plan's decision 6.
#[tokio::test]
async fn rows_left_by_an_interrupted_move_are_deleted_at_start() {
    let f = fixture().await;
    let run = f.run(OLD).await;
    sqlx::query("update runs set events_archived_at = ? where id = ?")
        .bind(Utc::now().to_rfc3339())
        .bind(run)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let kept = f.run(OLD).await;

    f.engine.finish_interrupted().await.unwrap();

    assert_eq!(f.rows(run).await, 0);
    assert!(f.rows(kept).await > 0, "a run not marked keeps its rows");
}

#[tokio::test]
async fn a_run_whose_folder_cannot_be_written_keeps_its_rows_and_holds_up_nobody() {
    let f = fixture().await;
    let blocker = f.dir.join("blocker");
    fs::write(&blocker, "a file, so nothing can be created under it").unwrap();
    let stuck = Uuid::now_v7();
    let stuck_seed = Seed {
        ended_ago: 2 * 24 * 60,
        ..OLD
    };
    f.insert_run(stuck, f.developer, &stuck_seed, &blocker.join("run"))
        .await;
    f.record(stuck, &stuck_seed).await;
    let next = f.run(OLD).await;
    let stuck_rows = f.rows(stuck).await;

    for _ in 0..4 {
        let _ = f.engine.archive_step(cutoff()).await;
    }

    assert_eq!(f.rows(next).await, 0, "the run behind it is moved");
    assert_eq!(f.rows(stuck).await, stuck_rows, "no event is lost");
    assert!(f.archived_at(stuck).await.is_none());
}

// The plan's decision 12: at most three large backup copies.
#[tokio::test]
async fn opening_the_database_keeps_at_most_three_large_backups() {
    let dir = env::temp_dir().join(format!("hulahoop-event-archive-backups-{}", Uuid::now_v7()));
    Db::open(&dir).await.unwrap().pool.close().await;
    let backups = dir.join("backups");
    let _ = fs::remove_dir_all(&backups);
    fs::create_dir_all(&backups).unwrap();
    const LARGE: u64 = 300 * 1024 * 1024;
    let copies = [
        ("1", LARGE),
        ("2", 1024),
        ("3", LARGE),
        ("4", LARGE),
        ("5", LARGE),
    ];
    for (n, len) in copies {
        let path = backups.join(format!("hulahoop-20260101-00000{n}.sqlite"));
        // Sparse: the length is what counts, not the blocks.
        File::create(&path).unwrap().set_len(len).unwrap();
    }
    fs::write(backups.join("hulahoop-20260101-000003.sqlite-wal"), "wal").unwrap();

    // Opening takes a sixth, small copy; five are kept, and of the large ones
    // only those among the newest three.
    Db::open(&dir).await.unwrap().pool.close().await;

    let mut left: Vec<String> = fs::read_dir(&backups)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with("hulahoop-20260101"))
        .collect();
    left.sort();
    assert_eq!(
        left,
        vec![
            "hulahoop-20260101-000002.sqlite",
            "hulahoop-20260101-000004.sqlite",
            "hulahoop-20260101-000005.sqlite",
        ],
        "the oldest goes by count, the third-newest large copy by size, with its -wal"
    );
    let _ = fs::remove_dir_all(&dir);
}
