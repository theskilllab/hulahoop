//! A turn in a repository that does not ignore `.hulahoop` commits only what
//! the agent changed: the runner keeps its own files out by itself.
//!
//! Each test runs one real turn of the fake agent against a fake server, in a
//! mirror cloned from an origin with no `.gitignore`, and reads the head the
//! turn reported from the mirror.

use super::concurrent_runs::{
    executable, fake_server_with_status, posted_to, sh, temp_root, until_finished,
};
use super::{contract, Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::{env, fs};

/// The agent changes `a.txt` and, as a project's test command does, writes
/// a JUnit report under the runner's folder.
const AGENT: &str =
    "echo changed > a.txt\nmkdir -p .hulahoop\necho '<testsuites/>' > .hulahoop/junit.xml\n";

/// What one turn left behind.
struct Turn {
    completion: Value,
    events: Vec<Value>,
    mirror: PathBuf,
}

impl Turn {
    /// The paths the reported head changes from `main`.
    fn head_changes(&self) -> Vec<String> {
        assert_eq!(
            self.completion["status"], "succeeded",
            "{}",
            self.completion
        );
        let head = self.completion["commit"]
            .as_str()
            .unwrap_or_else(|| panic!("no commit: {}", self.completion));
        let listed = sh(
            &self.mirror,
            "jj",
            &["diff", "--from", "main", "--to", head, "--name-only"],
        );
        listed.lines().map(str::to_string).collect()
    }

    /// The text of `path` in the reported head.
    fn head_file(&self, path: &str) -> String {
        let head = self.completion["commit"].as_str().unwrap();
        sh(&self.mirror, "jj", &["file", "show", "-r", head, path])
    }
}

/// An origin whose one commit holds `a.txt` and `files`, and no `.gitignore`.
fn origin(root: &Path, files: &[(&str, &str)]) -> PathBuf {
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    for (name, text) in files {
        let path = origin.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    sh(&origin, "git", &["add", "-A"]);
    let identity = ["-c", "user.email=t@example.test", "-c", "user.name=t"];
    let mut commit = identity.to_vec();
    commit.extend(["commit", "-qm", "one"]);
    sh(&origin, "git", &commit);
    origin
}

/// A checkout made the way a runner without the exclusion made one, whose
/// working copy already took in the runner's folder.
fn an_old_checkout(origin: &Path, mirror: &Path, checkout: &Path) {
    fs::create_dir_all(mirror.parent().unwrap()).unwrap();
    let parent = mirror.parent().unwrap();
    sh(
        parent,
        "jj",
        &[
            "git",
            "clone",
            "--colocate",
            "--",
            origin.to_str().unwrap(),
            mirror.to_str().unwrap(),
        ],
    );
    fs::create_dir_all(checkout.parent().unwrap()).unwrap();
    let name = format!("issue-{}", checkout.file_name().unwrap().to_string_lossy());
    let at = checkout.to_str().unwrap();
    sh(
        mirror,
        "jj",
        &["workspace", "add", at, "--name", &name, "-r", "main"],
    );
    fs::create_dir_all(checkout.join(".hulahoop/memory")).unwrap();
    fs::write(checkout.join(".hulahoop/memory/old.md"), "old note\n").unwrap();
    sh(checkout, "jj", &["status"]);
    let leaked = sh(checkout, "jj", &["diff", "--name-only"]);
    assert!(
        leaked.contains(".hulahoop/memory/old.md"),
        "the old checkout took the folder in: {leaked}"
    );
}

/// Runs one turn of an agent running `agent` in a checkout of an origin
/// holding `files`, through `environment`. With `old`, the mirror and the
/// checkout already exist, made without the exclusion.
async fn turn(
    tag: &str,
    files: &[(&str, &str)],
    environment: &str,
    agent: &str,
    old: bool,
) -> Turn {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let run = uuid::Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    fs::create_dir_all(&artifacts).unwrap();
    let tools = root.join("tools");
    let bin = tools.join("bin");
    fs::create_dir_all(&bin).unwrap();
    // `direnv exec . <cmd>` lays out `.direnv/` as the real one does, then
    // runs `<cmd>`; anything else succeeds.
    executable(
        &bin.join("direnv"),
        "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; mkdir -p .direnv; : > .direnv/flake-profile; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
    );
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", bin.display()));
    let script = tools.join("fake-agent.sh");
    executable(&script, &format!("#!/bin/sh\n{agent}echo done\n"));
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let origin = origin(&root, files);
    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let checkout = contract::checkout_dir(&data, &project.to_string(), &issue);
    if old {
        an_old_checkout(&origin, &mirror, &checkout);
    }
    let spec = json!({
        "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
        "agent_name": "Developer", "timeout_minutes": 1,
        "artifact_dir": artifacts, "input_path": data.join("input.json"),
        "repo_path": mirror, "clone_url": origin,
        "checkout_project_id": project, "issue_id": issue,
        "base_bookmark": "main", "attempt": 1,
        "issue": { "title": "Change a" },
        "repository": {
            "environment": environment, "setup_command": "", "format_command": "",
        },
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
    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    Turn {
        completion,
        events,
        mirror,
    }
}

/// Done when 1, 2 and 3 (host): in a repository with no `.gitignore`, the
/// head changes the agent's file only, and no `.gitignore` appears.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_repository_without_a_gitignore_commits_only_the_agents_change() {
    let turn = turn("own-host", &[], "host", AGENT, false).await;
    assert_eq!(turn.head_changes(), ["a.txt"]);
}

/// Done when 1, 2 and 3 (flake): the same through the flake, and the
/// `.envrc` the runner generates is not in the head either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flake_repository_without_a_gitignore_commits_only_the_agents_change() {
    let turn = turn(
        "own-flake",
        &[("flake.nix", "{ }\n")],
        "flake",
        AGENT,
        false,
    )
    .await;
    assert_eq!(turn.head_changes(), ["a.txt"]);
}

/// Done when 4: a checkout made before the change, whose working copy had
/// already taken the folder in, gets the exclusion on its next turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_checkout_made_before_the_change_is_clean_on_its_next_turn() {
    let turn = turn("own-old", &[], "host", AGENT, true).await;
    assert_eq!(turn.head_changes(), ["a.txt"]);
}

/// A repository that tracks a file under `.hulahoop/`: the run says so on
/// its events and the head leaves the file as the repository has it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tracked_file_under_the_folder_is_left_alone_and_reported() {
    let tracked = ".hulahoop/skills/x/SKILL.md";
    let agent = format!("{AGENT}mkdir -p .hulahoop/skills/x\necho rewritten > {tracked}\n");
    let turn = turn(
        "own-tracked",
        &[(tracked, "committed\n")],
        "host",
        &agent,
        false,
    )
    .await;
    assert_eq!(turn.head_changes(), ["a.txt"]);
    assert_eq!(turn.head_file(tracked), "committed");
    let note = "This repository tracks 1 file(s) under .hulahoop/. The run leaves them as they are: nothing it writes there is committed. Removing them from the repository is a person's choice.";
    assert!(
        turn.events
            .iter()
            .any(|event| event["kind"] == "stderr" && event.to_string().contains(note)),
        "the run's events say so: {:#?}",
        turn.events
    );
}
