//! Every run starts light: it reserves only its allowance until it is
//! granted build room, by the claim's answer or, when that answer was lost,
//! by its heartbeat. A light run that holds more than its allowance without
//! asking is stopped; one that asked and was granted goes on.

use super::concurrent_runs::{
    envelope, executable, fake_server_with_status, posted_to, temp_root, until_finished, Seen,
};
use super::{host_cores, Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use crate::resources::Need;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time;

const GIB: u64 = 1 << 30;

/// A repo-less run of the fake adapter that starts light, with `allowance`
/// as its need's memory.
fn light_envelope(root: &Path, run_id: &str, allowance: u64) -> Value {
    let mut light = envelope(root, run_id);
    light["spec"]["sandbox"] = json!("off");
    light["need"] = json!({
        "memoryBytes": allowance,
        "diskBytes": 1_000_000,
        "cpuCores": 0.5,
        "light": true,
        "rank": { "tier": 1, "dueDay": 20000, "priority": 2, "queuedAtMs": 1234, "family": 0 },
    });
    light
}

/// A claim's answer granting `run_id` build room.
fn grant(run_id: &str, memory: u64) -> Value {
    json!({ "room": {
        "runId": run_id,
        "need": { "memoryBytes": memory, "diskBytes": 2_000_000, "cpuCores": 1.0 },
    }})
}

/// A script the fake agent runs until the file `release` is there.
fn waits_for(release: &Path) -> String {
    format!(
        "#!/bin/sh\ni=0\nwhile [ ! -e '{release}' ]; do\n  i=$((i+1)); [ $i -gt 400 ] && exit 7\n  sleep 0.1\ndone\n",
        release = release.display()
    )
}

fn executor(base: &str, root: &Path) -> Executor {
    let client = Client::new(&Connection::remote(base, "token", root.to_path_buf())).unwrap();
    Executor::new(client, root.to_path_buf())
}

/// Polls `holds` every 100 ms for up to `seconds`.
async fn within(seconds: u64, holds: impl Fn() -> bool) -> bool {
    for _ in 0..seconds * 10 {
        if holds() {
            return true;
        }
        time::sleep(Duration::from_millis(100)).await;
    }
    holds()
}

/// The fake agent gets no runner environment, so it is handed curl by its
/// full path.
fn curl() -> PathBuf {
    env::var_os("PATH")
        .and_then(|path| {
            env::split_paths(&path)
                .map(|dir| dir.join("curl"))
                .find(|curl| curl.is_file())
        })
        .expect("curl on PATH")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_light_run_starts_beside_a_granted_one_and_is_not_heavy() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("light-beside");
    let release = root.join("release");
    let script = root.join("fake-agent.sh");
    executable(&script, &waits_for(&release));
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let (granted, light) = (
        uuid::Uuid::now_v7().to_string(),
        uuid::Uuid::now_v7().to_string(),
    );
    let mut first = envelope(&root, &granted);
    first["spec"]["sandbox"] = json!("off");
    let claims = Arc::new(Mutex::new(
        vec![first, light_envelope(&root, &light, 1_000_000)].into_iter(),
    ));
    let (base, seen) = fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, claims.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        _ => (200, json!({})),
    })
    .await;
    let executor = executor(&base, &root);

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert!(!executor.tick("runner", &mut live, 4).await.unwrap());
    assert_eq!(live.len(), 2);
    assert!(!live[0].watch.meter.is_light());
    assert!(live[1].watch.meter.is_light());
    assert_eq!(live[1].watch.meter.live_use().need.memory_bytes, 1_000_000);

    let claims = posted_to(&seen, "/internal/runs/claim");
    assert_eq!(claims.len(), 3);
    for claim in &claims {
        assert_eq!(claim["rooms"], true, "{claim}");
    }
    assert_eq!(claims[1]["capacity"]["heavy"], 1, "{}", claims[1]);
    assert_eq!(claims[2]["capacity"]["running"], 2, "{}", claims[2]);
    assert_eq!(claims[2]["capacity"]["heavy"], 1, "{}", claims[2]);
    // The light run takes no share of the cores from the next run's figure.
    assert_eq!(
        claims[2]["capacity"]["shareCores"],
        json!(host_cores().len() as f64 / 2.0)
    );

    fs::write(&release, "").unwrap();
    until_finished(&live, 30).await;
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// The agent asks for build room and is told to wait; its run is
/// remembered as waiting; a later claim grants it, and the same agent goes
/// on and ends well, its granted need reserved from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_asked_waits_and_goes_on_once_granted() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("asked-granted");
    let run = uuid::Uuid::now_v7().to_string();
    let open = Arc::new(AtomicBool::new(false));
    let handed = Arc::new(AtomicBool::new(false));
    let first = Arc::new(Mutex::new(Some(light_envelope(&root, &run, GIB))));
    let (server_open, server_run) = (open.clone(), run.clone());
    let (base, seen) = fake_server_with_status(move |path, _| {
        let open = server_open.load(Ordering::SeqCst);
        match path {
            "/internal/runs/claim" => {
                if let Some(envelope) = first.lock().unwrap().take() {
                    return (200, envelope);
                }
                if open && !handed.swap(true, Ordering::SeqCst) {
                    return (200, grant(&server_run, 8_000_000));
                }
                (200, Value::Null)
            }
            "/internal/jobs/claim" => (200, Value::Null),
            "/mcp" => {
                let state = if open { "granted" } else { "waiting" };
                (
                    200,
                    json!({ "jsonrpc": "2.0", "id": 1, "result": {
                        "content": [{ "type": "text", "text": state }]
                    }}),
                )
            }
            path if path.ends_with("/heartbeat") && !open => (
                200,
                json!({ "status": "running", "room": { "state": "waiting" } }),
            ),
            path if path.ends_with("/heartbeat") => (200, json!({ "status": "running" })),
            _ => (200, json!({})),
        }
    })
    .await;
    let script = root.join("fake-agent.sh");
    executable(
        &script,
        &format!(
            r#"#!/bin/sh
i=0
while :; do
  answer=$('{curl}' -s -X POST -H 'Content-Type: application/json' -d '{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"ask_for_build_room","arguments":{{}}}}}}' '{base}/mcp')
  case "$answer" in *granted*) echo 'granted, building'; exit 0;; esac
  i=$((i+1)); [ $i -gt 400 ] && exit 7
  sleep 0.2
done
"#,
            curl = curl().display(),
        ),
    );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let executor = executor(&base, &root);

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert!(
        within(15, || live[0].watch.waits_for_room()).await,
        "the heartbeat's `waiting` is remembered"
    );
    assert!(live[0].watch.meter.is_light());
    assert!(!posted_to(&seen, "/mcp").is_empty(), "the agent asked");

    open.store(true, Ordering::SeqCst);
    assert!(
        executor.tick("runner", &mut live, 4).await.unwrap(),
        "a claim answered with a grant did something"
    );
    assert!(!live[0].watch.meter.is_light());
    assert_eq!(live[0].watch.meter.need().memory_bytes, 8_000_000);
    assert!(!executor.tick("runner", &mut live, 4).await.unwrap());

    until_finished(&live, 30).await;
    assert!(live.iter().all(LiveRun::is_finished));
    let claims = posted_to(&seen, "/internal/runs/claim");
    assert_eq!(claims[1]["capacity"]["heavy"], 0, "{}", claims[1]);
    assert_eq!(claims[2]["capacity"]["heavy"], 1, "{}", claims[2]);
    assert!(!live[0].watch.waits_for_room());

    let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    assert_eq!(completions.len(), 1);
    assert_eq!(completions[0]["status"], "succeeded", "{}", completions[0]);
    assert!(completions[0]["stop_kind"].is_null(), "{}", completions[0]);
    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    let starts = events
        .iter()
        .filter(|event| event["kind"] == "prompt")
        .count();
    assert_eq!(starts, 1, "the same agent went on: {events:?}");
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// Serves `light` to the first claim and `then` to the second, and nothing
/// after; heartbeats answer `heartbeat`.
async fn serve_light(light: Value, then: Value, heartbeat: Value) -> (String, Seen) {
    let claims = Arc::new(AtomicUsize::new(0));
    fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => match claims.fetch_add(1, Ordering::SeqCst) {
            0 => (200, light.clone()),
            1 => (200, then.clone()),
            _ => (200, Value::Null),
        },
        "/internal/jobs/claim" => (200, Value::Null),
        path if path.ends_with("/heartbeat") => (200, heartbeat.clone()),
        _ => (200, json!({})),
    })
    .await
}

/// A light run that holds more than its small allowance and never asks
/// is stopped and says why; the server starts it again and tells it to ask.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_light_run_over_its_allowance_is_stopped() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("over-allowance");
    let script = root.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\nsleep 60\necho 'never stopped'\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let (base, seen) = serve_light(
        light_envelope(&root, &run, 100_000),
        Value::Null,
        json!({ "status": "running" }),
    )
    .await;
    let executor = executor(&base, &root);

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 40).await;
    assert!(live.iter().all(LiveRun::is_finished), "the run was stopped");
    let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    assert_eq!(completions.len(), 1);
    let body = &completions[0];
    assert_eq!(body["status"], "failed", "{body}");
    assert_eq!(body["stop_kind"], "over_allowance", "{body}");
    let error = body["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("this run was stopped because it used more than the "),
        "{error}"
    );
    assert!(
        error.contains("a turn starts with, without asking for build room: it held "),
        "{error}"
    );
    assert!(
        error
            .lines()
            .next()
            .unwrap_or_default()
            .ends_with("It is started again by itself and told to ask first."),
        "{error}"
    );
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// The same run, granted build room before its first sample, is not held
/// to the allowance and ends by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_light_run_that_was_granted_is_not_stopped_for_its_allowance() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("granted-not-stopped");
    let script = root.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\nsleep 12\necho 'built'\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let (base, seen) = serve_light(
        light_envelope(&root, &run, 100_000),
        grant(&run, GIB),
        json!({ "status": "running" }),
    )
    .await;
    let executor = executor(&base, &root);

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert!(!live[0].watch.meter.is_light());
    until_finished(&live, 40).await;
    let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    assert_eq!(completions.len(), 1);
    let body = &completions[0];
    assert_eq!(body["status"], "succeeded", "{body}");
    assert!(body["stop_kind"].is_null(), "{body}");
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A claim's grant that never reached the runner is repaired by the
/// heartbeat's `granted`, keeping the first need's rank.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_grant_is_repaired_by_the_heartbeat() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("lost-grant");
    let release = root.join("release");
    let script = root.join("fake-agent.sh");
    executable(&script, &waits_for(&release));
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let light = light_envelope(&root, &run, GIB);
    let first = Need::from_envelope(&light["need"]);
    let (base, _seen) = serve_light(
        light,
        Value::Null,
        json!({ "status": "running", "room": { "state": "granted", "need": { "memoryBytes": 8_000_000 } } }),
    )
    .await;
    let executor = executor(&base, &root);

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert!(live[0].watch.meter.is_light());
    assert!(
        within(12, || !live[0].watch.meter.is_light()).await,
        "two heartbeats applied the grant"
    );
    let need = live[0].watch.meter.need();
    assert_eq!(need.memory_bytes, 8_000_000);
    assert_eq!(need.rank, first.rank);
    assert_eq!(need.disk_bytes, first.disk_bytes);
    assert!(!live[0].watch.waits_for_room());

    fs::write(&release, "").unwrap();
    until_finished(&live, 30).await;
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}
