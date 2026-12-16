//! A run says how long it took to get ready: one `prepared` event, posted
//! before its `prompt`, naming only the steps that ran, and one log line
//! that says the same. Each test runs one real turn of the fake adapter
//! against a fake server.

use super::concurrent_runs::{
    envelope, executable, fake_server_with_status, posted_to, sh, temp_root, until_finished,
};
use super::{Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// An origin with one commit on `main`.
fn origin(root: &Path) -> String {
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    sh(&origin, "git", &["add", "-A"]);
    sh(
        &origin,
        "git",
        &[
            "-c",
            "user.email=t@example.test",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "one",
        ],
    );
    origin.display().to_string()
}

/// A repository run on the host, with `true` as its setup command and no
/// reference repositories.
fn repository_envelope(root: &Path, run: &str) -> Value {
    let data = root.join("data");
    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let spec = json!({
        "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
        "agent_name": "Developer", "timeout_minutes": 1,
        "artifact_dir": data.join("runs").join(run), "input_path": data.join("input.json"),
        "repo_path": mirror, "clone_url": origin(root),
        "checkout_project_id": uuid::Uuid::now_v7(), "issue_id": uuid::Uuid::now_v7(),
        "base_bookmark": "main", "repo_base_bookmark": "main", "attempt": 1,
        "issue": { "title": "Change a" },
        "repository": {
            "environment": "host",
            "setup_command": "true",
            "format_command": "",
        },
    });
    json!({
        "run": { "id": run },
        "spec": spec,
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    })
}

/// Runs the claim `envelope` makes for a fresh run id with `data` as the
/// runner's data directory, and returns every event the run posted, in
/// order.
async fn events_of(
    tag: &str,
    envelope: impl FnOnce(&Path, &str) -> Value,
    data_of: impl FnOnce(&Path) -> PathBuf,
) -> Vec<Value> {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let data = data_of(&root);
    fs::create_dir_all(&data).unwrap();
    let run = uuid::Uuid::now_v7().to_string();
    fs::create_dir_all(data.join("runs").join(&run)).unwrap();
    let script = root.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\necho done\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let queue = Arc::new(Mutex::new(vec![envelope(&root, &run)].into_iter()));
    let (base, seen) = fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        _ => (200, json!({})),
    })
    .await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    assert!(live.iter().all(LiveRun::is_finished), "the run finished");
    drop(test_env);

    let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let completion = completions.first().expect("the run completed");
    assert_eq!(completion["status"], "succeeded", "{completion}");
    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    let _ = fs::remove_dir_all(root);
    events
}

/// Checks that `events` hold one `prepared` event, before the `prompt`,
/// whose steps are exactly `steps` and whose total is their sum, and one
/// log line that begins `Prepared in `.
fn assert_prepared(events: &[Value], steps: &[&str]) {
    let kinds: Vec<&str> = events.iter().filter_map(|e| e["kind"].as_str()).collect();
    let prepared: Vec<usize> = (0..events.len())
        .filter(|&i| events[i]["kind"] == "prepared")
        .collect();
    assert_eq!(prepared.len(), 1, "one prepared event: {kinds:?}");
    let prompt = kinds
        .iter()
        .position(|kind| *kind == "prompt")
        .expect("the agent was prompted");
    assert!(prepared[0] < prompt, "prepared comes first: {kinds:?}");

    let payload = &events[prepared[0]]["payload"];
    let ms = payload["ms"].as_object().expect("ms is an object");
    let mut keys: Vec<&str> = ms.keys().map(String::as_str).collect();
    keys.sort_unstable();
    let mut expected = steps.to_vec();
    expected.sort_unstable();
    assert_eq!(keys, expected, "only the steps that ran: {payload}");
    let sum: u64 = ms.values().map(|v| v.as_u64().expect("whole ms")).sum();
    assert_eq!(
        payload["total_ms"].as_u64(),
        Some(sum),
        "total_ms is the sum of the steps: {payload}"
    );

    let lines: Vec<&str> = events
        .iter()
        .filter(|e| e["kind"] == "stderr")
        .filter_map(|e| e["payload"]["line"].as_str())
        .filter(|line| line.starts_with("Prepared in "))
        .collect();
    assert_eq!(lines.len(), 1, "one Prepared line in the log: {events:#?}");
    for step in steps {
        assert!(lines[0].contains(&format!(" {step} ")), "{}", lines[0]);
    }
}

/// A repository run with a setup command and no reference repositories
/// names fetch, checkout, environment, setup and home, and nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repository_run_says_how_long_each_step_before_the_agent_took() {
    let events = events_of("prepared-repo", repository_envelope, |root| {
        root.join("data")
    })
    .await;
    assert_prepared(
        &events,
        &["fetch", "checkout", "environment", "setup", "home"],
    );
}

/// A scratch run has no fetch, checkout or setup: it names environment and
/// home only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scratch_run_names_only_environment_and_home() {
    let events = events_of("prepared-scratch", envelope, |root| root.to_path_buf()).await;
    assert_prepared(&events, &["environment", "home"]);
}
