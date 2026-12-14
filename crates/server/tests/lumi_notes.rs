//! Acceptance tests for "Lumi is given the notes that matter" (piece 2 of
//! "Lumi remembers"). Every test reads what the server queued for the runner:
//! the `lumi` job's `system_prompt` and its `notes` record.
//!
//! What these tests fix (the task's Contract and plan):
//! - After the snapshot, a `## Notes` section holds one fenced JSON object
//!   with `about_you` (the asker's private notes, at most 12, newest change
//!   first), `shared` (at most 8 shared notes) and `left_out`. With nothing
//!   given and nothing left out the prompt is today's, byte for byte.
//! - With no decision model, `shared` is the notes search over the question.
//!   With one, the model is asked one `noul` question per candidate (keys
//!   `n1`, `n2`, …) in one request; its yes-answers are given. An error, a
//!   timeout or no usable answer falls back to the search.
//! - The payload carries `notes: {given, left_out, chosen_by, pick}`.
//! - Giving notes writes nothing: the `memories` rows are equal before and after.

use chrono::{Duration, Utc};
use hulahoop_server::api::ApiState;
use hulahoop_server::auth;
use hulahoop_server::db::Db;
use hulahoop_server::decision;
use hulahoop_server::engine::Engine;
use hulahoop_server::lumi::LUMI_PROMPT;
use hulahoop_server::routines::routine::NewRoutine;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::time::{self, Instant};
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-lumi-notes";
const DECISION_KEY: &str = "sk-or-lumi-notes";
const LUMI_MODEL: &str = "opencode-go/model-x";
const NOTES_OPEN: &str = "\n## Notes\n\n```json\n";
const SNAPSHOT_OPEN: &str = "\n\n## Workspace snapshot\n\n```json\n";

/// What the fake Decisions API answers, and what it was asked. A question
/// whose instructions contain one of `yes_for` reads yes; any other reads no.
#[derive(Default)]
struct Fake {
    yes_for: Vec<String>,
    refuse_all: bool,
    fails_with: Option<u16>,
    delay_ms: u64,
    asked: Vec<Value>,
}

fn answer_for(fake: &Fake, question: &Value) -> Value {
    if fake.refuse_all {
        return json!({"type": "refusal"});
    }
    let text = question["instructions"].as_str().unwrap_or_default();
    let yes = fake
        .yes_for
        .iter()
        .any(|wanted| text.contains(wanted.as_str()));
    json!({"type": "noul", "noul": if yes { 0.95 } else { 0.05 }})
}

async fn decisions_api(fake: Arc<Mutex<Fake>>) -> String {
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::{routing, Json, Router};
    async fn decide(
        State(fake): State<Arc<Mutex<Fake>>>,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        let (out, fails_with, delay_ms) = {
            let mut fake = fake.lock().unwrap();
            fake.asked.push(body.clone());
            let mut out = Map::new();
            for (key, question) in body["questions"].as_object().unwrap() {
                out.insert(key.clone(), answer_for(&fake, question));
            }
            (out, fake.fails_with, fake.delay_ms)
        };
        if delay_ms > 0 {
            time::sleep(StdDuration::from_millis(delay_ms)).await;
        }
        if let Some(status) = fails_with {
            let error = json!({"error": {"message": "upstream is down"}});
            return (StatusCode::from_u16(status).unwrap(), Json(error));
        }
        let reply = json!({"id": "gen-1", "model": body["model"], "answers": out,
            "usage": {"input_tokens": 3000, "output_tokens": 0, "cost": 0.0001}});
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

/// "Local" with its owner (A) and a member Bo (B), project Alpha with
/// repository `alpha`, Lumi on a harness, and a fake decision model that is
/// not connected yet.
struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    owner: Uuid,
    member: Uuid,
    project: Uuid,
    repo: Uuid,
    fake: Arc<Mutex<Fake>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn seed(db: &Db, workspace: Uuid) -> (Uuid, Uuid, Uuid) {
    let (project, repo, member) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let then = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Alpha','ALP',?)")
        .bind(project).bind(workspace).bind(&then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'alpha','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(&then)
        .execute(&db.pool).await.unwrap();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Bo', 'bo@example.test', ?)",
    )
    .bind(member)
    .bind(&then)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(workspace)
    .bind(member)
    .execute(&db.pool)
    .await
    .unwrap();
    (project, repo, member)
}

async fn fixture_timed(decision_timeout: StdDuration) -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-lumi-notes-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let (project, repo, member) = seed(&db, workspace).await;
    let fake = Arc::new(Mutex::new(Fake::default()));
    let mut engine = Engine::new(db);
    engine.decision_api = decisions_api(fake.clone()).await;
    engine.decision_timeout = decision_timeout;
    let engine = Arc::new(engine);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    engine
        .set_workspace_lumi(workspace, "pi", LUMI_MODEL)
        .await
        .unwrap();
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
        owner,
        member,
        project,
        repo,
        fake,
    }
}

async fn fixture() -> Fixture {
    fixture_timed(StdDuration::from_millis(700)).await
}

impl Fixture {
    async fn token(&self, user: Uuid) -> String {
        auth::create_api_token(&self.engine.db, user, "mcp")
            .await
            .unwrap()
            .1
    }

    /// `save_note` as `user`; the note's id. It must be a new note.
    async fn save(&self, user: Uuid, args: Value) -> String {
        let bearer = self.token(user).await;
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": "save_note", "arguments": args}});
        let res = self
            .http
            .post(format!("{}/mcp", self.base))
            .bearer_auth(bearer)
            .header("accept", "application/json, text/event-stream")
            .json(&body)
            .send()
            .await
            .unwrap();
        let envelope: Value = res.json().await.unwrap();
        let result = &envelope["result"];
        assert_eq!(result["isError"], false, "save_note {args}: {envelope}");
        let saved: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            saved["outcome"] == "added" || saved["outcome"] == "replaced",
            "{args}: {saved}"
        );
        saved["id"].as_str().unwrap().to_string()
    }

    async fn connect_model(&self) {
        self.engine
            .set_agent_key(decision::ENTRY, DECISION_KEY)
            .await
            .unwrap();
        self.fake.lock().unwrap().asked.clear();
    }

    /// `asked_by` asks Lumi `text`; the queued job's payload.
    async fn ask(&self, asked_by: Uuid, text: &str) -> Value {
        self.engine
            .ask_lumi(self.workspace, text, None, asked_by)
            .await
            .unwrap_or_else(|error| panic!("askLumi was refused: {error:#}"));
        self.newest_job().await
    }

    async fn newest_job(&self) -> Value {
        let payload: String = sqlx::query_scalar(
            "select payload from runner_jobs where kind = 'lumi' order by created_at desc, rowid desc limit 1",
        )
        .fetch_one(&self.engine.db.pool)
        .await
        .expect("a lumi job is queued");
        serde_json::from_str(&payload).unwrap()
    }

    /// Every `memories` row, whole, to compare before and after.
    async fn memories(&self) -> String {
        sqlx::query_scalar(
            "select coalesce(group_concat(row, char(10)), '') from (select quote(id) || '|' || quote(workspace_id) || '|' || quote(scope) || '|' || quote(scope_ref) || '|' || quote(private_to) || '|' || quote(kind) || '|' || quote(title) || '|' || quote(body) || '|' || quote(author) || '|' || quote(created_at) || '|' || quote(updated_at) || '|' || quote(last_used_at) || '|' || quote(use_count) || '|' || quote(replaced_by) || '|' || quote(archived_at) as row from memories order by id)",
        )
        .fetch_one(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// The questions of each request that asked about notes (`n1`, `n2`, …).
    fn note_requests(&self) -> Vec<Value> {
        let fake = self.fake.lock().unwrap();
        let about_notes = |request: &&Value| {
            request["questions"]
                .as_object()
                .is_some_and(|questions| questions.keys().any(|key| is_note_key(key)))
        };
        let asked = fake.asked.iter().filter(about_notes);
        asked.map(|request| request["questions"].clone()).collect()
    }

    fn model_says_yes_to(&self, wanted: &str) {
        self.fake.lock().unwrap().yes_for.push(wanted.to_string());
    }
}

fn is_note_key(key: &str) -> bool {
    key.strip_prefix('n')
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

fn note(scope: &str, title: &str, body: &str) -> Value {
    json!({"scope": scope, "kind": "fact", "title": title, "body": body})
}

fn private(title: &str, body: &str) -> Value {
    json!({"scope": "person", "kind": "preference", "title": title, "body": body})
}

fn prompt(payload: &Value) -> &str {
    payload["system_prompt"].as_str().expect("a system prompt")
}

/// The `## Notes` section's JSON, after asserting it follows the snapshot.
fn notes_section(payload: &Value) -> Option<Value> {
    let text = prompt(payload);
    let at = text.find(NOTES_OPEN)?;
    let snapshot = text.find("## Workspace snapshot").expect("a snapshot");
    assert!(snapshot < at, "the notes follow the snapshot");
    let body = &text[at + NOTES_OPEN.len()..];
    let end = body.find("\n```\n").expect("the notes' fence closes");
    Some(serde_json::from_str(&body[..end]).expect("the notes section is JSON"))
}

fn titles(section: &Value, key: &str) -> Vec<String> {
    section[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is a list: {section}"))
        .iter()
        .map(|n| n["title"].as_str().unwrap().to_string())
        .collect()
}

fn given(payload: &Value) -> Vec<String> {
    let given = payload["notes"]["given"].as_array();
    let given = given.unwrap_or_else(|| panic!("notes.given is a list: {payload}"));
    given
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect()
}

const WORDS: [&str; 13] = [
    "apples", "harbour", "violin", "granite", "tulips", "comet", "lantern", "meadow", "pepper",
    "quartz", "saffron", "tundra", "walnut",
];

const OTHER: [&str; 13] = [
    "bricks", "cobalt", "dunes", "ember", "fjord", "glacier", "hazel", "ivory", "juniper", "kelp",
    "lilac", "maple", "nectar",
];

// --- What Lumi is given --------------------------------------------------------

/// Done when 1: a preference saved before the 12-message window still reaches
/// the prompt.
#[tokio::test]
async fn a_preference_older_than_the_window_is_in_the_prompt() {
    let f = fixture().await;
    let id = f
        .save(
            f.owner,
            private(
                "Answer me in short sentences",
                "Rosa reads replies on a phone.",
            ),
        )
        .await;
    for turn in 0..13 {
        f.ask(f.owner, &format!("Status of board item number {turn}?"))
            .await;
    }
    let payload = f.ask(f.owner, "What moved today?").await;
    let history = payload["history"].to_string();
    assert!(!history.contains("short sentences"), "{history}");
    let section = notes_section(&payload).expect("the prompt has a Notes section");
    assert_eq!(
        titles(&section, "about_you"),
        ["Answer me in short sentences"]
    );
    assert_eq!(
        section["about_you"][0]["body"],
        "Rosa reads replies on a phone."
    );
    assert_eq!(given(&payload), [id]);
}

/// Done when 2: after a replace only the new note is given.
#[tokio::test]
async fn after_a_replace_only_the_new_note_is_in_the_prompt() {
    let f = fixture().await;
    let old = f
        .save(
            f.owner,
            private("Reply in French", "Rosa practises French."),
        )
        .await;
    let mut args = private("Reply in Spanish", "Rosa moved on to Spanish.");
    args["replaces"] = json!(old);
    let new = f.save(f.owner, args).await;
    let payload = f.ask(f.owner, "What moved today?").await;
    let text = prompt(&payload);
    assert!(text.contains("Reply in Spanish"), "{text}");
    assert!(
        !text.contains("Reply in French"),
        "the replaced note is gone"
    );
    assert_eq!(given(&payload), [new]);
}

/// Done when 3: 13 private notes and 10 matches give 12 and 8, and the rest
/// is counted in `left_out`, in the prompt and on the payload.
#[tokio::test]
async fn at_most_twelve_and_eight_are_given_and_the_rest_is_counted() {
    let f = fixture().await;
    for (word, other) in WORDS.iter().zip(OTHER) {
        let title = format!("{word} matters");
        f.save(f.owner, private(&title, &format!("{other} too.")))
            .await;
    }
    for (word, other) in WORDS.iter().zip(OTHER).take(10) {
        let title = format!("{other} deploy");
        f.save(
            f.member,
            note("workspace", &title, &format!("{word} {other}.")),
        )
        .await;
    }
    let payload = f.ask(f.owner, "How do we deploy?").await;
    let section = notes_section(&payload).expect("the prompt has a Notes section");
    let about = titles(&section, "about_you");
    assert_eq!(about.len(), 12, "{section}");
    assert!(
        !about.contains(&"apples matters".to_string()),
        "oldest left out"
    );
    assert_eq!(about[0], "walnut matters", "newest change first");
    assert_eq!(titles(&section, "shared").len(), 8, "{section}");
    let left_out = json!({"about_you": 1, "shared": 2});
    assert_eq!(section["left_out"], left_out, "{section}");
    assert_eq!(payload["notes"]["left_out"], left_out, "{payload}");
    assert_eq!(given(&payload).len(), 20);
    assert_eq!(payload["notes"]["chosen_by"], "search");
    assert_eq!(payload["notes"]["pick"], Value::Null);
}

/// The section's objects carry exactly the contract's keys.
#[tokio::test]
async fn the_notes_section_has_the_contracts_keys() {
    let f = fixture().await;
    f.save(f.owner, private("Quiet mornings", "No pings before nine."))
        .await;
    let args = json!({"scope": "project", "kind": "decision", "project": f.project.to_string(),
                      "title": "Releases need a deploy window", "body": "Tuesdays only."});
    f.save(f.owner, args).await;
    let payload = f.ask(f.owner, "When can we deploy releases?").await;
    let section = notes_section(&payload).expect("the prompt has a Notes section");
    let keys = |value: &Value| {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&section), ["about_you", "left_out", "shared"]);
    assert_eq!(keys(&section["left_out"]), ["about_you", "shared"]);
    let about = &section["about_you"][0];
    assert_eq!(keys(about), ["body", "id", "kind", "title", "updated"]);
    let shared = &section["shared"][0];
    assert_eq!(
        keys(shared),
        ["body", "id", "kind", "of", "scope", "title", "updated"]
    );
    assert_eq!(shared["scope"], "project");
    assert_eq!(shared["of"], "Alpha");
    assert_eq!(shared["kind"], "decision");
    let updated = shared["updated"].as_str().unwrap();
    assert!(updated.ends_with('Z') && updated.len() == 20, "{updated}");
}

// --- Who sees which notes ------------------------------------------------------

/// Done when 6: A's private note is not given to B; A's workspace, project
/// and repository notes are, each with what it is `of`.
#[tokio::test]
async fn a_private_note_stays_with_its_person_and_shared_ones_reach_others() {
    let f = fixture().await;
    f.save(
        f.owner,
        private("Billing is my favourite", "Rosa's billing secret."),
    )
    .await;
    f.save(
        f.owner,
        note(
            "workspace",
            "Billing invoices go out monthly",
            "First Monday.",
        ),
    )
    .await;
    let mut project = note(
        "project",
        "Billing lives in Alpha",
        "The Alpha team owns it.",
    );
    project["project"] = json!(f.project.to_string());
    f.save(f.owner, project).await;
    let mut repo = note(
        "repository",
        "Billing code sits under src",
        "Module billing.",
    );
    repo["repository"] = json!(f.repo.to_string());
    f.save(f.owner, repo).await;

    let payload = f.ask(f.member, "Tell me about billing").await;
    let text = prompt(&payload);
    assert!(!text.contains("Billing is my favourite"), "{text}");
    assert!(!text.contains("billing secret"), "{text}");
    let section = notes_section(&payload).expect("the prompt has a Notes section");
    assert_eq!(titles(&section, "about_you"), Vec::<String>::new());
    let shared = section["shared"].as_array().unwrap();
    let of = |title: &str| {
        let found = shared.iter().find(|n| n["title"] == title);
        let found = found.unwrap_or_else(|| panic!("{title} is given: {section}"));
        (found["scope"].clone(), found["of"].clone())
    };
    let workspace = of("Billing invoices go out monthly");
    assert_eq!(workspace, (json!("workspace"), Value::Null));
    assert_eq!(
        of("Billing lives in Alpha"),
        (json!("project"), json!("Alpha"))
    );
    let repository = of("Billing code sits under src");
    assert_eq!(repository, (json!("repository"), json!("alpha")));
    assert_eq!(shared.len(), 3, "{section}");
}

/// Done when 7: a workspace with no notes gets today's prompt, byte for byte,
/// and the payload still records that nothing was given.
#[tokio::test]
async fn a_workspace_with_no_notes_gets_todays_prompt() {
    let f = fixture().await;
    let payload = f.ask(f.owner, "What moved today?").await;
    let text = prompt(&payload);
    let head = format!("{LUMI_PROMPT}{SNAPSHOT_OPEN}");
    let snapshot = text
        .strip_prefix(&head)
        .and_then(|rest| rest.strip_suffix("\n```\n"))
        .unwrap_or_else(|| panic!("the prompt is the prompt and the snapshot: {text}"));
    let snapshot: Value = serde_json::from_str(snapshot).expect("the snapshot is JSON");
    let today = format!(
        "{LUMI_PROMPT}{SNAPSHOT_OPEN}{}\n```\n",
        serde_json::to_string_pretty(&snapshot).unwrap()
    );
    assert_eq!(text, today);
    assert!(!text.contains("## Notes"));
    let nothing = json!({"given": [], "left_out": {"about_you": 0, "shared": 0},
                         "chosen_by": "search", "pick": null});
    assert_eq!(payload["notes"], nothing, "{payload}");
}

/// Done when 8: a routine's firing is given the notes of the person it acts
/// for, and not another person's.
#[tokio::test]
async fn a_firing_carries_its_persons_notes() {
    let f = fixture().await;
    let bos = f
        .save(
            f.member,
            private("Bo wants numbers first", "Lead with counts."),
        )
        .await;
    f.save(f.owner, private("Rosa wants prose", "No tables."))
        .await;
    let new = NewRoutine {
        name: "Daily recap".into(),
        prompt: "Sum up what moved on the board.".into(),
        every: "daily".into(),
        at: "09:00".into(),
        weekday: None,
    };
    let routine = f
        .engine
        .create_routine(f.workspace, f.member, new, None)
        .await
        .unwrap();
    let at = routine
        .next_fire_at
        .expect("an active routine has a next run");
    let fired = f.engine.fire_due_routines(at).await.unwrap();
    assert_eq!(fired.len(), 1);
    let payload = f.newest_job().await;
    assert!(payload["routine"].is_object(), "the job is the firing's");
    let text = prompt(&payload);
    assert!(text.contains("Bo wants numbers first"), "{text}");
    assert!(!text.contains("Rosa wants prose"), "{text}");
    assert_eq!(given(&payload), [bos]);
}

// --- The decision model's pick -------------------------------------------------

/// Done when 4: a model that says yes to a note sharing no word with the
/// question gets it given; one request, at most 30 `noul` questions.
#[tokio::test]
async fn the_model_picks_a_note_the_search_would_miss() {
    let f = fixture().await;
    let id = f
        .save(
            f.owner,
            note(
                "workspace",
                "Reza reviews release notes before every tag",
                "Ask first.",
            ),
        )
        .await;
    f.save(
        f.owner,
        note("workspace", "Lunch is at noon", "Canteen on floor two."),
    )
    .await;
    f.connect_model().await;
    f.model_says_yes_to("Reza reviews");
    let before = f.memories().await;
    let payload = f.ask(f.owner, "cut 0.1.6").await;
    assert_eq!(f.memories().await, before, "giving notes writes nothing");

    let requests = f.note_requests();
    assert_eq!(requests.len(), 1, "one request: {requests:?}");
    let questions = requests[0].as_object().unwrap();
    assert!(
        questions.len() <= 30 && questions.len() >= 2,
        "{questions:?}"
    );
    let reza = questions
        .values()
        .find(|q| q["instructions"].as_str().unwrap().contains("Reza reviews"))
        .expect("the note is a candidate");
    assert_eq!(reza["type"], "noul");
    let instructions = reza["instructions"].as_str().unwrap();
    assert!(
        instructions.starts_with("A person asked an assistant the question in the text. Would this saved note change or inform a good answer? Note (fact): Reza reviews release notes before every tag. Ask first."),
        "{instructions}"
    );

    let section = notes_section(&payload).expect("the prompt has a Notes section");
    let shared = titles(&section, "shared");
    assert_eq!(shared, ["Reza reviews release notes before every tag"]);
    assert_eq!(given(&payload), [id]);
    let notes = &payload["notes"];
    assert_eq!(notes["chosen_by"], "decision_model", "{notes}");
    assert_eq!(notes["pick"]["error"], Value::Null, "{notes}");
    assert!(notes["pick"]["model"].is_string(), "{notes}");
    assert!(notes["pick"]["latency_ms"].is_i64(), "{notes}");
}

/// Done when 4, second half: with no model connected the search's notes are
/// given and the job is queued, with no request made.
#[tokio::test]
async fn with_no_model_the_search_gives_the_notes() {
    let f = fixture().await;
    let id = f
        .save(
            f.owner,
            note("workspace", "Invoices are sent monthly", "First Monday."),
        )
        .await;
    f.save(
        f.owner,
        note("workspace", "Lunch is at noon", "Canteen on floor two."),
    )
    .await;
    let payload = f.ask(f.owner, "When are invoices sent?").await;
    assert!(
        f.fake.lock().unwrap().asked.is_empty(),
        "no model was asked"
    );
    let section = notes_section(&payload).expect("the prompt has a Notes section");
    assert_eq!(titles(&section, "shared"), ["Invoices are sent monthly"]);
    assert_eq!(given(&payload), [id]);
    assert_eq!(payload["notes"]["chosen_by"], "search");
    assert_eq!(payload["notes"]["pick"], Value::Null);
}

/// Two notes, one the search finds for "invoices": the fallback's answer.
async fn fallback_case(f: &Fixture) -> (String, String) {
    let invoices = f
        .save(
            f.owner,
            note("workspace", "Invoices are sent monthly", "First Monday."),
        )
        .await;
    f.save(
        f.owner,
        note("workspace", "Lunch is at noon", "Canteen on floor two."),
    )
    .await;
    f.connect_model().await;
    f.model_says_yes_to("Lunch");
    (invoices, f.memories().await)
}

fn assert_fell_back(payload: &Value, invoices: &str) {
    let section = notes_section(payload).expect("the prompt has a Notes section");
    assert_eq!(titles(&section, "shared"), ["Invoices are sent monthly"]);
    assert_eq!(given(payload), [invoices]);
    let notes = &payload["notes"];
    assert_eq!(notes["chosen_by"], "search", "{notes}");
    let error = notes["pick"]["error"].as_str();
    assert!(
        error.is_some_and(|e| !e.is_empty()),
        "pick.error is set: {notes}"
    );
    assert_eq!(notes["pick"]["cost_usd"], Value::Null, "{notes}");
}

/// Done when 5: a model that errors falls back to the search.
#[tokio::test]
async fn a_model_that_errors_falls_back_to_the_search() {
    let f = fixture().await;
    let (invoices, before) = fallback_case(&f).await;
    f.fake.lock().unwrap().fails_with = Some(500);
    let payload = f.ask(f.owner, "When are invoices sent?").await;
    assert_eq!(f.note_requests().len(), 1);
    assert_fell_back(&payload, &invoices);
    assert_eq!(f.memories().await, before, "giving notes writes nothing");
}

/// Done when 5: a model slower than the timeout falls back to the search, and
/// the question does not wait for it.
#[tokio::test]
async fn a_model_that_outlasts_the_timeout_falls_back_to_the_search() {
    let f = fixture_timed(StdDuration::from_millis(300)).await;
    let (invoices, before) = fallback_case(&f).await;
    f.fake.lock().unwrap().delay_ms = 1_500;
    let started = Instant::now();
    let payload = f.ask(f.owner, "When are invoices sent?").await;
    assert!(
        started.elapsed() < StdDuration::from_millis(1_400),
        "the pick gave up at its timeout: {:?}",
        started.elapsed()
    );
    assert_fell_back(&payload, &invoices);
    assert_eq!(f.memories().await, before, "giving notes writes nothing");
}

/// A model that answers none of the questions is no usable answer: the search.
#[tokio::test]
async fn a_model_that_refuses_every_question_falls_back_to_the_search() {
    let f = fixture().await;
    let (invoices, before) = fallback_case(&f).await;
    f.fake.lock().unwrap().refuse_all = true;
    let payload = f.ask(f.owner, "When are invoices sent?").await;
    assert_fell_back(&payload, &invoices);
    assert_eq!(f.memories().await, before, "giving notes writes nothing");
}

/// Done when 5: a model that answers no to every note gives no shared notes,
/// not the search's.
#[tokio::test]
async fn a_model_that_says_no_to_all_gives_no_shared_notes() {
    let f = fixture().await;
    let (_, before) = fallback_case(&f).await;
    f.fake.lock().unwrap().yes_for.clear();
    f.save(f.owner, private("Quiet mornings", "No pings before nine."))
        .await;
    let before_private = f.memories().await;
    assert_ne!(before, before_private);
    let payload = f.ask(f.owner, "When are invoices sent?").await;
    assert_eq!(f.note_requests().len(), 1);
    let section = notes_section(&payload).expect("the private note is still given");
    assert_eq!(titles(&section, "shared"), Vec::<String>::new());
    assert_eq!(titles(&section, "about_you"), ["Quiet mornings"]);
    let notes = &payload["notes"];
    assert_eq!(notes["chosen_by"], "decision_model", "{notes}");
    assert_eq!(notes["pick"]["error"], Value::Null, "{notes}");
    assert_eq!(
        f.memories().await,
        before_private,
        "giving notes writes nothing"
    );
}

/// The model sees the question as its state, never the whole prompt.
#[tokio::test]
async fn the_models_state_is_the_question() {
    let f = fixture().await;
    fallback_case(&f).await;
    f.ask(f.owner, "When are invoices sent?").await;
    let fake = f.fake.lock().unwrap();
    let request = fake
        .asked
        .iter()
        .find(|r| {
            r["questions"]
                .as_object()
                .unwrap()
                .keys()
                .any(|k| is_note_key(k))
        })
        .expect("the model was asked about notes");
    let state = request.to_string();
    assert!(state.contains("When are invoices sent?"), "{state}");
    assert!(!state.contains("## Workspace snapshot"), "{state}");
}
