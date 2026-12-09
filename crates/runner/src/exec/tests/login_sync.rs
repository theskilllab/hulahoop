//! A sign-in one run's harness refreshed reaches the other live runs on the
//! same stored login within seconds, and a run that still ends on an expired
//! session is tried once more on the current sign-in.
//!
//! The fake provider is one file holding the only refresh token it accepts.
//! A harness that refreshes with that token gets a new pair, which cancels
//! the old one; with any other token it ends as Claude Code does on an
//! expired session.

use super::concurrent_runs::{
    closing, envelope, executable, fake_server_with_status, harness_turn_with, passes_of,
    posted_to, temp_root, tools_up, until_finished, verdict_recorded, Seen, RUN_TOKEN, TOOLS_SKILL,
};
use super::{Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use hulahoop_core::credential::oauth_expires;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{io, thread};
use tokio::time;
use tracing::{subscriber, Level};
use uuid::Uuid;

const EXPIRED_LINE: &str =
    "Failed to authenticate: OAuth session expired and could not be refreshed";

/// The sign-in every run is issued: long enough tokens for the redactor.
fn given_entry() -> Value {
    json!({"type": "oauth", "access": "given-access-0123456789", "refresh": "given-refresh-0123456789",
           "expires": 1_000})
}

/// A spec's credential for the stored login `row`, as a claim hands it out.
fn credential(row: &str) -> Value {
    json!({
        "env": [],
        "files": [[".pi/agent/auth.json", json!({"openai-codex": given_entry()}).to_string()]],
        "refresh": {"connector": "codex-sub", "row": row, "file": ".pi/agent/auth.json",
                    "key": "openai-codex", "format": "pi", "version": 0},
    })
}

/// The server's copy of the sign-in and its `login_version`.
type Stored = Arc<Mutex<(i64, Value)>>;

/// The server's sync rule: a later `expires` is stored and bumps the
/// version; a run whose version differs is given the stored entry.
fn sync_answer(stored: &Stored, body: &Value) -> Value {
    let mut stored = stored.lock().unwrap();
    let entry = &body["entry"];
    let newer = entry.is_object() && oauth_expires(entry) > oauth_expires(&stored.1);
    if newer {
        stored.0 += 1;
        stored.1 = entry.clone();
    }
    let given = (body["version"].as_i64() != Some(stored.0)).then(|| stored.1.clone());
    json!({"stored": newer, "version": stored.0, "entry": given.unwrap_or(Value::Null)})
}

/// The fake harness: `role` is read from `$ROOT/roles/<run id>`, so one
/// script serves every run of a test.
fn harness(root: &Path, roles: &str) -> String {
    format!(
        r#"#!/bin/sh
ROOT='{root}'
auth="$HOME/.pi/agent/auth.json"
role=$(cat "$ROOT/roles/$HULAHOOP_RUN_ID")
echo "pass=${{HULAHOOP_TURN_PASS:-first}}"
token_in() {{ sed -n 's/.*"refresh":"\([^"]*\)".*/\1/p' "$auth"; }}
# refresh <refresh token held> <name of the new pair> <expires>
refresh() {{
  if [ "$1" = "$(cat "$ROOT/provider")" ]; then
    printf '{{"openai-codex":{{"type":"oauth","access":"%s-access","refresh":"%s-refresh","expires":%s}}}}' "$2" "$2" "$3" > "$auth"
    printf '%s-refresh' "$2" > "$ROOT/provider"
  else
    echo '{EXPIRED_LINE}'
    exit 1
  fi
}}
wait_for() {{ i=0; while [ ! -e "$ROOT/$1" ]; do i=$((i+1)); [ $i -gt 300 ] && exit 9; sleep 0.1; done; }}
{roles}
{closing}
"#,
        root = root.display(),
        closing = closing("Finished."),
    )
}

struct Driven {
    root: PathBuf,
    runs: Vec<String>,
    live: Vec<LiveRun>,
    seen: Seen,
    stored: Stored,
    _env: TestEnv,
}

/// Starts one fake run per role, all issued the same stored login unless
/// a role's credential says otherwise, against a server that syncs.
async fn drive(tag: &str, roles: &[(&str, Option<Value>)], script: &str) -> Driven {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    fs::create_dir_all(root.join("roles")).unwrap();
    fs::write(root.join("provider"), "given-refresh-0123456789").unwrap();
    let path = root.join("fake-agent.sh");
    executable(&path, &harness(&root, script));
    test_env.set("HULAHOOP_FAKE_SCRIPT", &path);
    let row = Uuid::now_v7().to_string();
    let mut envelopes = Vec::new();
    let mut runs = Vec::new();
    for (role, own) in roles {
        let run = Uuid::now_v7().to_string();
        fs::write(root.join("roles").join(&run), role).unwrap();
        let mut handed = envelope(&root, &run);
        // The runs meet in the test's root, which a sandbox rightly refuses.
        handed["spec"]["sandbox"] = json!("off");
        // Hulahoop's tools, as every real run has them: a turn without them
        // is never tried again.
        handed["spec"]["mcp_token"] = json!(RUN_TOKEN);
        handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
        handed["spec"]["credential"] = own.clone().unwrap_or_else(|| credential(&row));
        envelopes.push(handed);
        runs.push(run);
    }
    let stored: Stored = Arc::new(Mutex::new((0, given_entry())));
    let (queue, keep) = (Arc::new(Mutex::new(envelopes.into_iter())), stored.clone());
    let (tools, recorded) = (tools_up(), verdict_recorded());
    let (base, seen) = fake_server_with_status(move |path, body| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        "/mcp" => tools(0),
        path if path.ends_with("/turn-result") => recorded(0),
        path if path.ends_with("/credential/sync") => (200, sync_answer(&keep, body)),
        // The hand-back at the end of a run stores on the same rule.
        path if path.ends_with("/credential") => (200, sync_answer(&keep, body)),
        _ => (200, json!({})),
    })
    .await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    for _ in roles {
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    }
    Driven {
        root,
        runs,
        live,
        seen,
        stored,
        _env: test_env,
    }
}

impl Driven {
    fn completion(&self, index: usize) -> Value {
        posted_to(
            &self.seen,
            &format!("/internal/runs/{}/complete", self.runs[index]),
        )
        .first()
        .expect("the run completed")
        .clone()
    }

    fn passes(&self, index: usize) -> Vec<String> {
        passes_of(&posted_to(
            &self.seen,
            &format!("/internal/runs/{}/events", self.runs[index]),
        ))
    }

    fn syncs(&self, index: usize) -> Vec<Value> {
        posted_to(
            &self.seen,
            &format!("/internal/runs/{}/credential/sync", self.runs[index]),
        )
    }
}

impl Drop for Driven {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// What A and B do in the two-run tests: A refreshes at once and stays
/// until B is done; B refreshes once A has, with what `held` says it holds.
fn two_runs(held_by_b: &str, b_waits: &str) -> String {
    format!(
        r#"case "$role" in
  a) refresh "$(token_in)" rotated-by-a-0123456789 2000
     touch "$ROOT/a-refreshed"
     wait_for b-done ;;
  b) trap 'touch "$ROOT/b-done"' EXIT
     {held_by_b}
     wait_for a-refreshed
     {b_waits}
     refresh "$held" rotated-by-b-0123456789 3000 ;;
esac"#
    )
}

/// Done when 1: two runs on one sign-in. A refreshes, which cancels the
/// refresh token B was given; B, reading its file again when its own
/// token runs out, finds A's sign-in there and carries on with no second try.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_reading_its_file_again_carries_on_with_the_others_refresh() {
    let script = two_runs("", "sleep 6\n     held=$(token_in)");
    let driven = drive("sync-reread", &[("a", None), ("b", None)], &script).await;
    until_finished(&driven.live, 60).await;
    let (a, b) = (driven.completion(0), driven.completion(1));
    assert_eq!(a["status"], "succeeded", "{a}");
    assert_eq!(b["status"], "succeeded", "{b}");
    assert_eq!(driven.passes(1), ["first"], "{b}");
    assert_ne!(b["tried_again"], true);
    let (version, entry) = driven.stored.lock().unwrap().clone();
    assert_eq!(version, 2, "both refreshes reached the server");
    assert_eq!(entry["access"], "rotated-by-b-0123456789-access");
}

/// Done when 1, for a harness that reads its sign-in only at start: B
/// refreshes with the cancelled token and ends on an expired session; its
/// second try starts on the sign-in A refreshed and finishes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_reads_only_at_start_finishes_on_its_second_try() {
    let script = two_runs("held=$(token_in)", "sleep 4");
    let driven = drive("sync-at-start", &[("a", None), ("b", None)], &script).await;
    until_finished(&driven.live, 60).await;
    let b = driven.completion(1);
    assert_eq!(b["status"], "succeeded", "{b}");
    assert_eq!(driven.passes(1), ["first", "again"], "{b}");
    assert_ne!(b["session_expired"], true, "{b}");
    assert_eq!(driven.completion(0)["status"], "succeeded");
}

/// Done when 2: the refreshed sign-in is with the server within seconds of
/// the harness writing it, while the harness is still running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refresh_reaches_the_server_while_the_run_goes_on() {
    let script = r#"refresh "$(token_in)" rotated-by-a-0123456789 2000
touch "$ROOT/a-refreshed"
wait_for release"#;
    let driven = drive("sync-seconds", &[("a", None)], script).await;
    for _ in 0..200 {
        if driven.root.join("a-refreshed").exists() {
            break;
        }
        time::sleep(Duration::from_millis(100)).await;
    }
    assert!(driven.root.join("a-refreshed").exists(), "the harness ran");
    let written = Instant::now();
    let mut reached = None;
    while written.elapsed() < Duration::from_secs(5) {
        if driven.stored.lock().unwrap().1["access"] == "rotated-by-a-0123456789-access" {
            reached = Some(written.elapsed());
            break;
        }
        time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!driven.live[0].is_finished(), "the run was still going");
    fs::write(driven.root.join("release"), "").unwrap();
    until_finished(&driven.live, 30).await;
    assert!(
        reached.is_some(),
        "the server did not have the refresh within 5 s of the harness writing it"
    );
    let handed: Vec<Value> = driven
        .syncs(0)
        .into_iter()
        .filter(|body| body["entry"].is_object())
        .collect();
    assert_eq!(handed.len(), 1, "the refresh is sent once: {handed:?}");
    assert_eq!(handed[0]["connector"], "codex-sub");
    assert_eq!(handed[0]["version"], 0);
}

/// A run on an API key has no sign-in to sync and makes no sync call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_on_an_api_key_makes_no_sync_call() {
    let key = json!({"env": [], "files": [[".pi/agent/auth.json",
        "{\"opencode-go\":{\"type\":\"api_key\",\"key\":\"some-key-0123456789\"}}"]]});
    let driven = drive("sync-key", &[("k", Some(key))], "sleep 5").await;
    until_finished(&driven.live, 30).await;
    assert_eq!(driven.completion(0)["status"], "succeeded");
    assert!(driven.syncs(0).is_empty());
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Done when 5, the runner's side: tokens refreshed mid-run, by this run's
/// harness or handed over from another's, are redacted like the ones in
/// the spec. Nothing the runner logs or posts, other than the sync and the
/// hand-back themselves, holds one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_refreshed_sign_in_reaches_a_log_an_event_or_a_completion() {
    let captured = Captured::default();
    let writer = captured.clone();
    // nextest runs each test in its own process, so the global subscriber
    // is this test's alone.
    let _ = subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(Level::TRACE)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let script = String::from(
        r#"case "$role" in
  a) refresh "$(token_in)" rotated-by-a-0123456789 2000
     sleep 3
     cat "$auth"; echo
     touch "$ROOT/a-refreshed"
     wait_for b-done ;;
  b) trap 'touch "$ROOT/b-done"' EXIT
     wait_for a-refreshed
     sleep 6
     cat "$auth"; echo
     refresh "$(token_in)" rotated-by-b-0123456789 3000
     sleep 3
     cat "$auth" ;;
esac"#,
    );
    let driven = drive("sync-redact", &[("a", None), ("b", None)], &script).await;
    until_finished(&driven.live, 60).await;
    let b = driven.completion(1);
    assert_eq!(b["status"], "succeeded", "{b}");
    thread::sleep(Duration::from_millis(200));

    let tokens = [
        "given-access-0123456789",
        "given-refresh-0123456789",
        "rotated-by-a-0123456789-access",
        "rotated-by-a-0123456789-refresh",
        "rotated-by-b-0123456789-access",
        "rotated-by-b-0123456789-refresh",
    ];
    let log = String::from_utf8_lossy(&captured.0.lock().unwrap()).to_string();
    let posted = driven.seen.lock().unwrap().clone();
    for token in tokens {
        assert!(!log.contains(token), "the runner's log holds {token}");
        for (path, body) in &posted {
            if path.ends_with("/credential/sync") || path.ends_with("/credential") {
                continue;
            }
            assert!(
                !body.to_string().contains(token),
                "{path} was sent {token}: {body}"
            );
        }
    }
}

/// A spec whose harness can end on an expired session: Hulahoop's tools
/// and a stored sign-in.
fn signed_in(_: &Path, handed: &mut Value, _: &mut TestEnv) {
    handed["spec"]["credential"] = credential(&Uuid::now_v7().to_string());
}

/// Done when 4: an expired session gets a try of its own, besides the
/// general one for a harness that quit. Each is used once, so a turn that
/// was refused, then found its session expired, still finishes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_session_gets_its_own_try_on_the_current_sign_in() {
    let script = format!(
        r#"count="$HOME/passes"; echo x >> "$count"
case $(wc -l < "$count" | tr -d ' ') in
  1) echo 'refused' >&2; exit 1 ;;
  2) echo '{EXPIRED_LINE}'; exit 1 ;;
esac
{}"#,
        closing("Finished after all.")
    );
    let turn = harness_turn_with(
        "expired-own-try",
        "fake",
        &script,
        tools_up(),
        verdict_recorded(),
        signed_in,
    )
    .await;
    let body = &turn.completion;
    assert_eq!(turn.passes, ["first", "again", "again"], "{body}");
    assert_eq!(body["status"], "succeeded", "{body}");
    assert_ne!(body["session_expired"], true, "{body}");
}

/// Done when 4: a turn whose session is still expired after its tries
/// fails and says so, which is what blocks the task with the sign-in
/// reason; it is started three times, no more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_still_expired_after_its_tries_fails_and_says_so() {
    let script = format!("echo '{EXPIRED_LINE}'\nexit 1");
    let turn = harness_turn_with(
        "expired-twice",
        "fake",
        &script,
        tools_up(),
        verdict_recorded(),
        signed_in,
    )
    .await;
    let body = &turn.completion;
    assert_eq!(body["status"], "failed", "{body}");
    assert_eq!(body["session_expired"], true, "{body}");
    assert_eq!(body["tried_again"], true, "{body}");
    assert_eq!(turn.passes.len(), 3, "{:?}", turn.passes);
}

/// The watcher writes outside the sandbox into the home the harness reads
/// inside it, and every real run is sandboxed: a sign-in the server holds
/// reaches a sandboxed harness's file mid-run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sandboxed_harness_finds_the_synced_sign_in_in_its_home() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("sync-sandboxed");
    // The program lives beside the data directory: the sandbox shows a
    // program's directory, and that must not be the data's.
    let (tools, data) = (root.join("tools"), root.join("data"));
    fs::create_dir_all(&tools).unwrap();
    let run = Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    let script = tools.join("fake-agent.sh");
    executable(
        &script,
        &format!(
            r#"#!/bin/sh
auth="$HOME/.pi/agent/auth.json"
i=0
until grep -q stored-access "$auth"; do i=$((i+1)); [ $i -gt 150 ] && break; sleep 0.1; done
cp "$auth" '{}/auth-seen.json'
echo done
"#,
            artifacts.display()
        ),
    );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let mut handed = envelope(&data, &run);
    handed["spec"]["credential"] = credential(&Uuid::now_v7().to_string());
    let newer = json!({"type": "oauth", "access": "stored-access-0123456789",
                       "refresh": "stored-refresh-0123456789", "expires": 5_000});
    let stored: Stored = Arc::new(Mutex::new((1, newer)));
    let (queue, keep) = (Arc::new(Mutex::new(vec![handed].into_iter())), stored);
    let (base, seen) = fake_server_with_status(move |path, body| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        path if path.ends_with("/credential/sync") => (200, sync_answer(&keep, body)),
        _ => (200, json!({})),
    })
    .await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;

    let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = body.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{body}");
    let sandbox = body["sandbox"].as_str().unwrap_or_default();
    assert!(
        sandbox.starts_with("bwrap:") || sandbox.starts_with("seatbelt:"),
        "{body}"
    );
    let seen_file = fs::read_to_string(artifacts.join("auth-seen.json")).unwrap_or_default();
    let entry = &serde_json::from_str::<Value>(&seen_file).unwrap_or_default()["openai-codex"];
    assert_eq!(entry["access"], "stored-access-0123456789", "{seen_file}");
    assert_eq!(entry["refresh"], "stored-refresh-0123456789", "{seen_file}");
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}
