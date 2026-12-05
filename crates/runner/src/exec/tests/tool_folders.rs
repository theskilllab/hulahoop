//! A host repository's recorded tools, in a real turn and a real sandbox:
//! an approved tool folder is readable and its `bin` is on the setup's PATH,
//! a folder not sent is not there at all, a recorded cache variable points
//! into the repository's cache, and a setup that needs a missing program
//! says which.
//!
//! The setup command prints what it sees into `setup.log`, so each test
//! reads the sandbox from the inside.

use super::concurrent_runs::{
    executable, fake_server_with_status, posted_to, sh, temp_root, until_finished,
};
use super::{contract, Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What one turn left behind.
struct Turn {
    completion: Value,
    setup_log: String,
    checkout: PathBuf,
    /// `cache/<repo id>` under the turn's data directory.
    cache: PathBuf,
}

/// A folder outside the data directory, not on the runner's PATH, holding
/// `bin/hh-tool`, which prints `hh-tool ran`.
fn tool_folder(root: &Path) -> PathBuf {
    let folder = root.join("tools");
    fs::create_dir_all(folder.join("bin")).unwrap();
    executable(
        &folder.join("bin/hh-tool"),
        "#!/bin/sh\necho 'hh-tool ran'\n",
    );
    folder
}

/// A setup command that says what it sees of `folder`, of `hh-tool` and of
/// the cache variables, and never fails for it.
fn probe(folder: &Path) -> String {
    format!(
        r#"F='{}'
if [ -d "$F" ]; then echo 'folder: visible'; else echo 'folder: hidden'; fi
if command -v hh-tool >/dev/null 2>&1; then hh-tool; else echo 'hh-tool: not on PATH'; fi
if (echo x > "$F/written") 2>/dev/null; then echo 'folder: writable'; else echo 'folder: read-only'; fi
echo "E2E_CACHE=${{E2E_CACHE:-unset}}"
if [ -n "${{E2E_CACHE:-}}" ] && [ -d "$E2E_CACHE" ]; then echo 'cache folder: there'; fi
echo "CARGO_HOME=${{CARGO_HOME:-unset}}"
echo "HOME=$HOME"
"#,
        folder.display()
    )
}

/// An origin whose one commit holds `a.txt` and the `.gitignore` every
/// checkout needs.
fn origin(root: &Path) -> PathBuf {
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    sh(&origin, "git", &["add", "-A"]);
    let identity = ["-c", "user.email=t@example.test", "-c", "user.name=t"];
    let mut commit = identity.to_vec();
    commit.extend(["commit", "-qm", "one"]);
    sh(&origin, "git", &commit);
    origin
}

/// Runs one turn of a fake agent in a checkout of a host repository whose
/// envelope `repository` section is `section`, in the sandbox.
async fn turn(root: &Path, section: Value) -> Turn {
    let mut test_env = TestEnv::new().await;
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let run = uuid::Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    fs::create_dir_all(&artifacts).unwrap();
    let agent = root.join("agent");
    fs::create_dir_all(&agent).unwrap();
    let script = agent.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\necho changed > a.txt\necho done\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let (project, issue, repo) = (
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
    );
    let origin = origin(root);
    let mirror = data.join("mirrors").join(repo.to_string());
    let spec = json!({
        "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
        "agent_name": "Developer", "timeout_minutes": 1,
        "artifact_dir": artifacts, "input_path": data.join("input.json"),
        "repo_path": mirror, "clone_url": origin, "repo_id": repo,
        "checkout_project_id": project, "issue_id": issue,
        "base_bookmark": "main", "attempt": 1,
        "issue": { "title": "Change a" },
        "repository": section,
    });
    let envelope = json!({
        "run": { "id": run },
        "spec": spec,
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    });
    let queue = Arc::new(Mutex::new(vec![envelope].into_iter()));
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

    let completion = posted_to(&seen, &format!("/internal/runs/{run}/complete"))
        .first()
        .expect("the run completed")
        .clone();
    Turn {
        completion,
        setup_log: fs::read_to_string(artifacts.join("setup.log")).unwrap_or_default(),
        checkout: contract::checkout_dir(&data, &project.to_string(), &issue),
        cache: data.join("cache").join(repo.to_string()),
    }
}

fn host_section(setup: &str, tool_folders: Value, cache_variables: Value) -> Value {
    json!({
        "environment": "host",
        "setup_command": setup,
        "format_command": "",
        "tool_folders": tool_folders,
        "cache_variables": cache_variables,
    })
}

/// Whether `log` has `line`, as the command printed it to its stdout.
fn assert_line(log: &str, line: &str) {
    assert!(
        log.lines()
            .any(|seen| seen.strip_prefix("[stdout] ").unwrap_or(seen) == line),
        "no line {line:?} in setup.log:\n{log}"
    );
}

/// Done when 2: once the folder is sent (approved), the setup command runs a
/// program from it inside the sandbox, and cannot write into it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approved_tool_folder_is_readable_and_its_bin_is_on_the_setup_s_path() {
    let root = temp_root("tool-folder-approved");
    let folder = tool_folder(&root);
    let section = host_section(
        &probe(&folder),
        json!([{ "path": folder, "on_path": ["bin"] }]),
        json!([]),
    );
    let turn = turn(&root, section).await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    assert_line(&turn.setup_log, "folder: visible");
    assert_line(&turn.setup_log, "hh-tool ran");
    assert_line(&turn.setup_log, "folder: read-only");
    assert!(
        !folder.join("written").exists(),
        "the run wrote into the tool folder"
    );
    let sandbox = turn.completion["sandbox"].as_str().unwrap_or_default();
    assert!(
        sandbox.starts_with("bwrap:") || sandbox.starts_with("seatbelt:"),
        "the setup ran in the sandbox: {}",
        turn.completion
    );
    let _ = fs::remove_dir_all(root);
}

/// Done when 3: a folder the envelope does not send (pending or refused)
/// cannot be read, and its programs are not on the PATH.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_folder_not_sent_cannot_be_read() {
    let root = temp_root("tool-folder-pending");
    let folder = tool_folder(&root);
    let section = host_section(&probe(&folder), json!([]), json!([]));
    let turn = turn(&root, section).await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    assert_line(&turn.setup_log, "folder: hidden");
    assert_line(&turn.setup_log, "hh-tool: not on PATH");
    let _ = fs::remove_dir_all(root);
}

/// Done when 4 in a turn: a recorded folder that no run may read fails the
/// run before setup, saying which folder and why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_tool_folder_fails_the_run_with_its_reason() {
    let root = temp_root("tool-folder-refused");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let section = host_section(
        "echo setup ran",
        json!([{ "path": data, "on_path": [] }]),
        json!([]),
    );
    let turn = turn(&root, section).await;
    assert_eq!(turn.completion["status"], "failed", "{}", turn.completion);
    let error = turn.completion["error"].as_str().unwrap_or_default();
    assert!(
        error.contains(&format!(
            "This repository records the tool folder `{}`, which no run may read: it is Hulahoop's data or holds it.",
            data.display()
        )),
        "{error}"
    );
    assert!(
        !turn.setup_log.contains("setup ran"),
        "setup never started: {}",
        turn.setup_log
    );
    let _ = fs::remove_dir_all(root);
}

/// Done when 5: a recorded cache variable points at a folder of its own in
/// the repository's cache, which outlives the run; a name the run already
/// has is left as the runner sets it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recorded_cache_variable_points_into_the_repository_s_cache() {
    let root = temp_root("cache-variable");
    let folder = tool_folder(&root);
    let section = host_section(
        &format!("{}echo kept > \"$E2E_CACHE/fetched.txt\"\n", probe(&folder)),
        json!([]),
        json!(["E2E_CACHE", "CARGO_HOME", "HOME"]),
    );
    let turn = turn(&root, section).await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    let recorded = turn.cache.join("recorded/E2E_CACHE");
    assert_line(
        &turn.setup_log,
        &format!("E2E_CACHE={}", recorded.display()),
    );
    assert_line(&turn.setup_log, "cache folder: there");
    assert_eq!(
        fs::read_to_string(recorded.join("fetched.txt")).unwrap_or_default(),
        "kept\n",
        "what setup put in the cache is there after the run"
    );
    assert_line(
        &turn.setup_log,
        &format!("CARGO_HOME={}", turn.cache.join("cargo").display()),
    );
    assert!(
        !turn.setup_log.contains("recorded/HOME"),
        "the run's own HOME is not replaced: {}",
        turn.setup_log
    );
    assert!(
        !turn.checkout.join("fetched.txt").exists(),
        "nothing setup downloads lands in the checkout"
    );
    let _ = fs::remove_dir_all(root);
}

/// A setup whose program is on no PATH of the run names it, and says how to
/// fix it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setup_that_needs_a_missing_program_names_it() {
    let root = temp_root("missing-program");
    let section = host_section("hh-missing-a --all\nhh-missing-b", json!([]), json!([]));
    let turn = turn(&root, section).await;
    assert_eq!(turn.completion["status"], "failed", "{}", turn.completion);
    let error = turn.completion["error"].as_str().unwrap_or_default();
    assert_eq!(
        error.lines().next().unwrap_or_default(),
        "The repository's setup command needs `hh-missing-a`, `hh-missing-b`, which is not on this run's PATH. Install it on this machine, or record the folder it is in for this repository.",
        "{error}"
    );
    let _ = fs::remove_dir_all(root);
}

/// Exit 127 from a program that is there keeps the general sentence: the
/// probe finds nothing missing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setup_that_exits_127_from_inside_a_script_keeps_the_general_sentence() {
    let root = temp_root("exit-127");
    let section = host_section("sh -c 'exit 127'", json!([]), json!([]));
    let turn = turn(&root, section).await;
    assert_eq!(turn.completion["status"], "failed", "{}", turn.completion);
    let error = turn.completion["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("The repository's setup command failed (exit 127)"),
        "{error}"
    );
    assert!(!error.contains("needs `"), "{error}");
    let _ = fs::remove_dir_all(root);
}
