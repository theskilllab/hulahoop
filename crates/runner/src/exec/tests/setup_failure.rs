//! What a failed setup command means for the turn: the agent starts when the
//! checkout has conflicts or holds the task's own work, and is told so; it
//! does not start when the tree is the base's, when a program is missing or
//! when setup ran out of time. A run that ends before the agent reports at
//! once, with the setup's output as its error.
//!
//! Each test runs one real turn of the fake agent against a fake server, in
//! a repository whose origin has `main` and, for a rework, a `task` branch.

use super::concurrent_runs::{
    executable, fake_server_with_status, posted_to, sh, temp_root, until_finished,
};
use super::{Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A setup that fails while `a.txt` holds a conflict marker, and passes
/// once it does not. Nothing in it knows what the file is.
const NO_MARKERS: &str = "! grep -q '<<<<<<<' a.txt";

/// How the origin's branches differ when the turn starts.
#[derive(Clone, Copy)]
enum Shape {
    /// Only `main`: the turn starts on the base, with nothing of the task's.
    BaseOnly,
    /// `task` and `main` both changed `a.txt` since they parted.
    Conflicting,
    /// `task` added `b.txt`, `main` added `c.txt`: they merge cleanly.
    TaskWork,
}

/// What one turn left behind.
struct Turn {
    /// Every body the runner posted to `/complete`, in order.
    completions: Vec<Value>,
    /// The text of the turn's `prompt` event, when the agent started.
    prompt: Option<String>,
    /// Whether the fake agent ran.
    agent_ran: bool,
    /// How long the run took from claim to its last report.
    took: Duration,
}

impl Turn {
    fn completion(&self) -> &Value {
        self.completions.first().expect("the run completed")
    }
}

fn commit(origin: &Path, message: &str) {
    sh(origin, "git", &["add", "-A"]);
    sh(
        origin,
        "git",
        &[
            "-c",
            "user.email=t@example.test",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            message,
        ],
    );
}

/// An origin shaped as `shape`, with `main` checked out.
fn origin(root: &Path, shape: Shape) -> PathBuf {
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    commit(&origin, "one");
    let (task_file, main_file) = match shape {
        Shape::BaseOnly => return origin,
        Shape::Conflicting => (("a.txt", "task\n"), ("a.txt", "main\n")),
        Shape::TaskWork => (("b.txt", "b\n"), ("c.txt", "c\n")),
    };
    sh(&origin, "git", &["checkout", "-q", "-b", "task"]);
    fs::write(origin.join(task_file.0), task_file.1).unwrap();
    commit(&origin, "the task's work");
    sh(&origin, "git", &["checkout", "-q", "main"]);
    fs::write(origin.join(main_file.0), main_file.1).unwrap();
    commit(&origin, "main moves on");
    origin
}

/// Runs one turn of a fake agent that resolves `a.txt`, on a host
/// repository shaped as `shape` whose setup command is `setup`. The fake
/// server answers each post to `/complete` with what `complete` makes of
/// the count of earlier ones.
async fn turn(
    tag: &str,
    shape: Shape,
    setup: &str,
    complete: impl Fn(usize) -> (u16, Value) + Send + Sync + 'static,
) -> Turn {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let run = uuid::Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    fs::create_dir_all(&artifacts).unwrap();
    let agent = root.join("agent");
    fs::create_dir_all(&agent).unwrap();
    // The agent writes where its sandbox lets it and the diff does not see.
    let ran = artifacts.join("ran");
    let script = agent.join("fake-agent.sh");
    executable(
        &script,
        &format!(
            "#!/bin/sh\ntouch '{}'\nprintf 'resolved\\n' > a.txt\necho done\n",
            ran.display()
        ),
    );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let origin = origin(&root, shape);
    let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let head = match shape {
        Shape::BaseOnly => "main",
        Shape::Conflicting | Shape::TaskWork => "task",
    };
    let spec = json!({
        "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
        "agent_name": "Developer", "timeout_minutes": 1,
        "artifact_dir": artifacts, "input_path": data.join("input.json"),
        "repo_path": mirror, "clone_url": origin,
        "checkout_project_id": project, "issue_id": issue,
        "base_bookmark": head, "repo_base_bookmark": "main", "attempt": 2,
        "issue": { "title": "Change a" },
        "repository": {
            "environment": "host",
            "setup_command": setup,
            "format_command": "",
        },
    });
    let envelope = json!({
        "run": { "id": run },
        "spec": spec,
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    });
    let queue = Arc::new(Mutex::new(vec![envelope].into_iter()));
    let posts = Arc::new(Mutex::new(0usize));
    let (base, seen) = fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        path if path.ends_with("/complete") => {
            let mut count = posts.lock().unwrap();
            *count += 1;
            complete(*count - 1)
        }
        _ => (200, json!({})),
    })
    .await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    let started = Instant::now();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    let took = started.elapsed();
    assert!(live.iter().all(LiveRun::is_finished), "the run finished");
    drop(test_env);

    let prompt = posted_to(&seen, &format!("/internal/runs/{run}/events"))
        .iter()
        .find(|event| event["kind"] == "prompt")
        .and_then(|event| event["payload"]["text"].as_str().map(str::to_string));
    let turn = Turn {
        completions: posted_to(&seen, &format!("/internal/runs/{run}/complete")),
        prompt,
        agent_ran: ran.exists(),
        took,
    };
    let _ = fs::remove_dir_all(root);
    turn
}

fn accepted(_: usize) -> (u16, Value) {
    (200, json!({}))
}

/// Done when 1: a rework whose carry leaves `a.txt` conflicted, in a
/// repository whose setup fails on a conflicted file, starts the agent. Its
/// message names the conflicted path and says the setup command did not
/// pass, with the command and its failure; the agent resolves the file and
/// the turn succeeds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conflicted_rework_whose_setup_fails_still_starts_the_agent() {
    let turn = turn("setup-conflicted", Shape::Conflicting, NO_MARKERS, accepted).await;
    assert!(turn.agent_ran, "the agent started: {}", turn.completion());
    let prompt = turn.prompt.as_deref().expect("the turn's message was sent");
    assert!(prompt.contains("`a.txt`"), "names the conflict: {prompt}");
    assert!(
        prompt.contains(&format!("`{NO_MARKERS}`")),
        "names the setup command: {prompt}"
    );
    assert!(
        prompt.contains("The repository's setup command failed"),
        "carries the setup's failure: {prompt}"
    );
    let conflicts = prompt.find("`a.txt`").unwrap();
    let setup = prompt.find(&format!("`{NO_MARKERS}`")).unwrap();
    assert!(
        conflicts < setup,
        "the setup note follows the conflict note: {prompt}"
    );
    assert_eq!(
        turn.completion()["status"],
        "succeeded",
        "{}",
        turn.completion()
    );
}

/// Done when 2: setup fails on a tree that holds the task's own work and
/// no conflict; the task's changes may have broken it, so the agent starts
/// and is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_setup_on_the_task_s_own_work_starts_the_agent_with_the_note() {
    let turn = turn("setup-task-work", Shape::TaskWork, "false", accepted).await;
    assert!(turn.agent_ran, "the agent started: {}", turn.completion());
    let prompt = turn.prompt.as_deref().expect("the turn's message was sent");
    assert!(prompt.contains("`false`"), "names the command: {prompt}");
    assert!(
        prompt.contains("The repository's setup command failed"),
        "carries the setup's failure: {prompt}"
    );
}

/// Done when 2 and 3: setup fails on a tree identical to the base. The
/// task's work cannot have broken it, so no agent starts; the run itself
/// reports, at once and once, `failed` with the setup's output as its
/// error and an empty list of changed paths.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_setup_on_the_base_s_tree_ends_the_run_with_its_output() {
    let setup = "echo 'the last line setup printed'\nfalse";
    let turn = turn("setup-base", Shape::BaseOnly, setup, accepted).await;
    assert!(!turn.agent_ran, "no agent on the base's tree");
    assert_eq!(turn.completions.len(), 1, "{:#?}", turn.completions);
    let completion = turn.completion();
    assert_eq!(completion["status"], "failed", "{completion}");
    assert_eq!(completion["stop_kind"], "setup", "{completion}");
    let error = completion["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("The repository's setup command"),
        "{error}"
    );
    assert!(
        error.trim_end().ends_with("the last line setup printed"),
        "the error ends with setup's output: {error}"
    );
    assert_eq!(
        completion["changed_paths"],
        json!([]),
        "a list, never null: {completion}"
    );
    assert_eq!(completion["diff"], json!(""), "{completion}");
    assert!(
        turn.took < Duration::from_secs(25),
        "reported by the run, not left to the heartbeat limit: {:?}",
        turn.took
    );
}

/// Done when 2: a setup whose program is missing is the machine's problem,
/// so even a conflicted checkout does not start the agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_setup_program_does_not_start_the_agent_on_a_conflict() {
    let turn = turn(
        "setup-missing",
        Shape::Conflicting,
        "hh-missing-setup-program",
        accepted,
    )
    .await;
    assert!(!turn.agent_ran, "no agent when a program is missing");
    let completion = turn.completion();
    assert_eq!(completion["status"], "failed", "{completion}");
    let error = completion["error"].as_str().unwrap_or_default();
    assert!(error.contains("`hh-missing-setup-program`"), "{error}");
    assert_eq!(completion["changed_paths"], json!([]), "{completion}");
}

/// Done when 3 and 5 in a turn: the server refuses the setup failure's
/// report; the run says so and reports again, bare, with the real reason
/// first, not "the runner could not execute the run".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_setup_failure_report_is_sent_again_with_its_reason_first() {
    let turn = turn("setup-refused", Shape::BaseOnly, "false", |count| {
        if count == 0 {
            (
                422,
                json!("Failed to deserialize the JSON body into the target type: changed_paths: invalid type: null"),
            )
        } else {
            (200, json!({}))
        }
    })
    .await;
    assert_eq!(turn.completions.len(), 2, "{:#?}", turn.completions);
    let bare = &turn.completions[1];
    assert_eq!(bare["status"], "failed", "{bare}");
    let error = bare["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("The repository's setup command failed"),
        "the real reason stays first: {error}"
    );
    assert_eq!(bare["changed_paths"], json!([]), "{bare}");
}
