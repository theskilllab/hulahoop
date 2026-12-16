//! What a turn does when jj cannot read what the agent left: the run fails
//! with jj's message, publishes no head and abandons no commit, so the work
//! stays in its commit for a person. The same holds for the readings taken
//! once the tree is formatted (the commit id, its author, its patch) and for
//! a head bookmark jj refuses to set.
//!
//! Each test runs one real turn of the fake agent against a fake server, in
//! a repository whose origin has only `main`. jj is made to fail by a
//! wrapper named `jj` first on `PATH`: it passes every call to the real jj
//! until a marker file exists, and from then on fails each call whose
//! arguments hold one given word.

use super::concurrent_runs::{
    executable, fake_server_with_status, posted_to, sh, temp_root, until_finished,
};
use super::{Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What the wrapper prints in place of jj's answer.
const BROKEN: &str = "the operation log is broken";

/// The words that pick one of jj's readings out of the calls the runner makes.
const CHANGES: &str = "--name-only";
const CONFLICTS: &str = "resolve";
/// `jj log -r @`, the reading that names the turn's commit.
const REVISION: &str = "@";
/// The template that reads the commit's author, as `Vcs` passes it.
const AUTHOR: &str = "author.name() ++ \"\\n\" ++ author.email()";
/// `jj diff --git`, the reading that takes the turn's patch.
const PATCH: &str = "--git";
/// `jj bookmark set .. --allow-backwards`, which sets the turn's head.
const BOOKMARK: &str = "--allow-backwards";

/// Who makes the marker that turns the wrapper on.
#[derive(Clone, Copy)]
enum Marker {
    /// The fake agent, right after its change.
    Agent,
    /// The repository's format command, which runs after the agent.
    FormatCommand,
}

/// What one turn left behind.
struct Turn {
    completion: Value,
    /// `jj bookmark list` in the mirror, read with the real jj.
    bookmarks: String,
    /// The mutable, non-empty commits in the mirror, read with the real jj.
    kept: String,
    issue: uuid::Uuid,
}

/// The real jj, found on `PATH` before the wrapper goes in front of it.
fn real_jj() -> PathBuf {
    let path = env::var_os("PATH").expect("PATH is set");
    env::split_paths(&path)
        .map(|dir| dir.join("jj"))
        .find(|candidate| candidate.is_file())
        .expect("jj is on PATH")
}

/// What the wrapper does in place of a call it intercepts.
const FAIL: &str = "echo 'Error: the operation log is broken' >&2\n      exit 1";
/// A conflict listed the way `jj resolve --list` lists one.
const LIST_A_CONFLICT: &str = "echo 'a.txt    2-sided conflict'\n      exit 0";

/// A `jj` in `bin` that runs `action` for every call holding `word` once
/// `marker` exists.
fn wrapper(bin: &Path, marker: &Path, word: &str, action: &str) {
    fs::create_dir_all(bin).unwrap();
    executable(
        &bin.join("jj"),
        &format!(
            "#!/bin/sh\nif [ -e '{marker}' ]; then\n  for arg in \"$@\"; do\n    if [ \"$arg\" = '{word}' ]; then\n      {action}\n    fi\n  done\nfi\nexec '{real}' \"$@\"\n",
            marker = marker.display(),
            real = real_jj().display(),
        ),
    );
}

fn origin(root: &Path) -> PathBuf {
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
    origin
}

/// Runs one turn of a fake agent that changes `a.txt`, with jj running
/// `action` on `word` once `marker` has made the marker.
async fn turn(tag: &str, marker: Marker, word: &str, action: &str) -> Turn {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let run = uuid::Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    fs::create_dir_all(&artifacts).unwrap();
    let flag = artifacts.join("jj-breaks");
    wrapper(&root.join("bin"), &flag, word, action);

    let agent = root.join("agent");
    fs::create_dir_all(&agent).unwrap();
    let touch_flag = match marker {
        Marker::Agent => format!("touch '{}'\n", flag.display()),
        Marker::FormatCommand => String::new(),
    };
    let script = agent.join("fake-agent.sh");
    executable(
        &script,
        &format!("#!/bin/sh\nprintf 'changed\\n' > a.txt\n{touch_flag}echo the agent closed\n"),
    );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", root.join("bin").display()));

    let format_command = match marker {
        Marker::Agent => String::new(),
        Marker::FormatCommand => format!("touch '{}'", flag.display()),
    };
    let origin = origin(&root);
    let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let spec = json!({
        "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
        "agent_name": "Developer", "timeout_minutes": 1, "sandbox": "off",
        "artifact_dir": artifacts, "input_path": data.join("input.json"),
        "repo_path": mirror, "clone_url": origin,
        "checkout_project_id": project, "issue_id": issue,
        "base_bookmark": "main", "repo_base_bookmark": "main", "attempt": 2,
        "issue": { "title": "Change a" },
        "repository": {
            "environment": "host",
            "setup_command": "",
            "format_command": format_command,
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
    assert!(
        flag.exists(),
        "the marker was made, so the wrapper took over"
    );

    let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    assert_eq!(completions.len(), 1, "{completions:#?}");
    let read = |args: &[&str]| {
        let mut all = vec!["--ignore-working-copy"];
        all.extend_from_slice(args);
        sh(&mirror, "jj", &all)
    };
    let turn = Turn {
        completion: completions[0].clone(),
        bookmarks: read(&["bookmark", "list", "--all-remotes"]),
        kept: read(&[
            "log",
            "--no-graph",
            "-r",
            "mutable() & ~empty()",
            "-T",
            "commit_id ++ \"\\n\"",
        ]),
        issue,
    };
    let _ = fs::remove_dir_all(root);
    turn
}

/// What every unread ending shares: a failed run carrying jj's message,
/// no commit, the agent's report posted in full, and no head bookmark.
fn failed_and_unpublished(turn: &Turn) {
    let completion = &turn.completion;
    assert_eq!(completion["status"], "failed", "{completion}");
    let error = completion["error"].as_str().unwrap_or_default();
    assert!(error.contains(BROKEN), "carries jj's message: {error}");
    assert!(
        error.contains("was not published and stays in its commit"),
        "says the work stays: {error}"
    );
    assert_eq!(completion["commit"], Value::Null, "{completion}");
    let body = completion["body"].as_str().unwrap_or_default();
    assert!(
        body.contains("the agent closed"),
        "the full report was posted: {completion}"
    );
    let head = format!("issue/{}/head/", turn.issue);
    assert!(
        !turn.bookmarks.contains(&head),
        "no head bookmark is set: {}",
        turn.bookmarks
    );
}

/// The work was not abandoned: the turn's working copy is the only mutable,
/// non-empty commit in an origin that has only `main`.
fn work_kept(turn: &Turn) {
    assert!(
        !turn.kept.trim().is_empty(),
        "the turn's commit is still in the mirror"
    );
}

/// Done when 1: jj fails to say what changed; the run fails with its
/// message, the commit is not abandoned and no head is set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jj_error_reading_the_changes_fails_the_run_and_keeps_the_commit() {
    let turn = turn("unread-changes", Marker::Agent, CHANGES, FAIL).await;
    failed_and_unpublished(&turn);
    work_kept(&turn);
}

/// Done when 2: jj fails to list the conflicts; the run fails with its
/// message, `commit` is null and no head is set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jj_error_reading_the_conflicts_fails_the_run_and_publishes_no_head() {
    let turn = turn("unread-conflicts", Marker::Agent, CONFLICTS, FAIL).await;
    failed_and_unpublished(&turn);
    work_kept(&turn);
}

/// Done when 3: jj answers until the format command has run, then fails to
/// say what changed; the run fails and no head is published.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jj_error_after_formatting_fails_the_run_and_publishes_no_head() {
    let turn = turn("unread-formatted", Marker::FormatCommand, CHANGES, FAIL).await;
    failed_and_unpublished(&turn);
    work_kept(&turn);
}

/// Done when 4: a turn that left conflicts still fails with today's
/// sentence, and publishes nothing. This passes before the change too; it
/// guards the sentence the change must not alter.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_left_conflicts_still_fails_with_the_same_sentence() {
    let turn = turn("left-conflicts", Marker::Agent, CONFLICTS, LIST_A_CONFLICT).await;
    let completion = &turn.completion;
    assert_eq!(completion["status"], "failed", "{completion}");
    assert_eq!(
        completion["error"],
        json!("the turn left conflicts in a.txt, so its work was not published"),
        "{completion}"
    );
    assert_eq!(completion["commit"], Value::Null, "{completion}");
    let head = format!("issue/{}/head/", turn.issue);
    assert!(!turn.bookmarks.contains(&head), "{}", turn.bookmarks);
    work_kept(&turn);
}

/// Done when: jj fails to name the turn's commit after the agent's change;
/// the run fails, `commit` is null and no head bookmark is set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jj_error_naming_the_commit_fails_the_run_and_publishes_no_head() {
    let turn = turn("unread-revision", Marker::Agent, REVISION, FAIL).await;
    failed_and_unpublished(&turn);
    work_kept(&turn);
}

/// jj fails to read the commit's author; nothing is posted beside an empty
/// name, the run fails and no head is set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jj_error_reading_the_author_fails_the_run_and_publishes_no_head() {
    let turn = turn("unread-author", Marker::Agent, AUTHOR, FAIL).await;
    failed_and_unpublished(&turn);
    work_kept(&turn);
}

/// jj fails to give the turn's patch; an empty diff is not posted beside a
/// real head, the run fails and no head is set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jj_error_reading_the_patch_fails_the_run_and_publishes_no_head() {
    let turn = turn("unread-patch", Marker::Agent, PATCH, FAIL).await;
    failed_and_unpublished(&turn);
    work_kept(&turn);
}

/// jj refuses the head bookmark; the completion names no head the server
/// cannot resolve, and the error says the bookmark was not set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_head_bookmark_fails_the_run_and_publishes_no_head() {
    let turn = turn("refused-bookmark", Marker::Agent, BOOKMARK, FAIL).await;
    failed_and_unpublished(&turn);
    let error = turn.completion["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("could not set the turn's head bookmark"),
        "names the refused bookmark: {error}"
    );
    work_kept(&turn);
}
