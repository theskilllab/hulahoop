//! A turn a person's comment started sends the agent's first text as a
//! `first_words` event, once, while the run is still running; the server
//! shows it as the agent's reply. A run whose claim does not ask for it
//! never sends one. Each test runs one real turn of the fake adapter
//! against a fake server.

use super::concurrent_runs::{
    envelope, executable, fake_server_with_status, temp_root, until_finished,
};
use super::{Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::fs;
use std::sync::{Arc, Mutex};

const FIRST: &str = "I took your comment as: ISO dates. I will change the export first.";
const SECOND: &str = "Changed the export; the tests pass.";

/// The fake agent's script: two assistant messages, then exit.
fn script() -> String {
    let mut text = String::from("#!/bin/sh\n");
    for said in [FIRST, SECOND] {
        let message = json!({"type": "message_end", "message": {"role": "assistant",
            "content": [{"type": "text", "text": said}]}});
        text.push_str(&format!("cat <<'EOF'\n{message}\nEOF\n"));
    }
    text
}

/// Every POST the run made, in order: `(path, body)`.
async fn posts_of(tag: &str, first_words: Option<bool>) -> (String, Vec<(String, Value)>) {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let run = uuid::Uuid::now_v7().to_string();
    fs::create_dir_all(root.join("runs").join(&run)).unwrap();
    let agent = root.join("fake-agent.sh");
    executable(&agent, &script());
    test_env.set("HULAHOOP_FAKE_SCRIPT", &agent);
    let mut handed = envelope(&root, &run);
    if let Some(flag) = first_words {
        handed["spec"]["first_words"] = json!(flag);
    }

    let queue = Arc::new(Mutex::new(vec![handed].into_iter()));
    let (base, seen) = fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        _ => (200, json!({})),
    })
    .await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    assert!(live.iter().all(LiveRun::is_finished), "the run finished");
    drop(test_env);
    let posts = seen.lock().unwrap().clone();
    let _ = fs::remove_dir_all(root);
    (run, posts)
}

/// The positions and payloads of the run's `first_words` events.
fn first_words(run: &str, posts: &[(String, Value)]) -> Vec<(usize, Value)> {
    let events = format!("/internal/runs/{run}/events");
    posts
        .iter()
        .enumerate()
        .filter(|(_, (path, body))| *path == events && body["kind"] == "first_words")
        .map(|(at, (_, body))| (at, body["payload"].clone()))
        .collect()
}

/// Done when 6: with the flag, the first text is posted once, before the
/// run's completion, and the later text posts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_text_is_posted_once_before_the_run_ends() {
    let (run, posts) = posts_of("first-words-on", Some(true)).await;

    let sent = first_words(&run, &posts);
    assert_eq!(sent.len(), 1, "one first_words event: {posts:#?}");
    let (at, payload) = &sent[0];
    assert_eq!(payload, &json!({ "text": FIRST }));
    let completed = posts
        .iter()
        .position(|(path, _)| *path == format!("/internal/runs/{run}/complete"))
        .expect("the run completed");
    assert!(*at < completed, "sent while the run was still running");
}

/// Done when 6: without the flag, or with it false, nothing is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_flag_no_first_words_are_sent() {
    for (tag, flag) in [
        ("first-words-off", None),
        ("first-words-false", Some(false)),
    ] {
        let (run, posts) = posts_of(tag, flag).await;
        assert!(
            posts
                .iter()
                .any(|(path, _)| *path == format!("/internal/runs/{run}/complete")),
            "the run completed"
        );
        assert!(first_words(&run, &posts).is_empty(), "{posts:#?}");
    }
}
