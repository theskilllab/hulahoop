//! A repository's recorded setup and format commands, run through the
//! environment the repository uses, inside the run's sandbox.
//!
//! Each test runs one real turn against a fake server. Every program the
//! runner could reach for (`direnv`, `just`, `make`) is a stand-in on a
//! private PATH that appends its argv to `calls.log` in the run's artifact
//! directory, and the fake agent appends `agent`, so the log is the order in
//! which things ran.

use super::concurrent_runs::{
    executable, fake_server_with_status, posted_to, sh, temp_root, until_finished, Seen,
};
use super::{contract, Executor, LiveRun, TestEnv};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::{env, fs};

const JUSTFILE: &str = "setup:\n    echo set up\n\nfmt:\n    echo formatted\n";
const MAKEFILE: &str = "deps:\n\techo deps\n";

/// What one turn left behind.
struct Turn {
    /// The lines of `calls.log`: stand-ins called and the agent, in order.
    calls: Vec<String>,
    /// The body the runner posted to `/complete`.
    completion: Value,
    /// Every body the runner posted to `/internal/runs/{id}/repository`.
    recorded: Vec<Value>,
    checkout: PathBuf,
    artifacts: PathBuf,
}

/// The repository a turn runs in: the files of its only commit, the
/// envelope's `repository` section, and what the server answers when the
/// runner posts the files it was asked for.
struct Repository<'a> {
    files: &'a [(&'a str, &'a str)],
    section: Value,
    fill_reply: Value,
}

/// Stand-ins for every program a turn might run, each appending its argv to
/// `log`. `direnv exec . <cmd>` runs `<cmd>`, as the real one does.
fn stand_ins(bin: &Path, log: &Path) {
    fs::create_dir_all(bin).unwrap();
    let log = log.display();
    executable(
        &bin.join("direnv"),
        &format!(
            "#!/bin/sh\necho \"direnv $*\" >> '{log}'\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n"
        ),
    );
    executable(
        &bin.join("just"),
        &format!("#!/bin/sh\necho \"just $*\" >> '{log}'\n"),
    );
    executable(
        &bin.join("make"),
        &format!(
            "#!/bin/sh\nif [ -f Makefile ]; then where='Makefile here'; else where='no Makefile'; fi\necho \"make $* ($where)\" >> '{log}'\n"
        ),
    );
}

/// An origin whose one commit holds `files`, plus the `.gitignore` every
/// checkout needs for Hulahoop's own files.
fn origin(root: &Path, files: &[(&str, &str)]) -> PathBuf {
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    for (name, text) in files {
        fs::write(origin.join(name), text).unwrap();
    }
    sh(&origin, "git", &["add", "-A"]);
    let identity = ["-c", "user.email=t@example.test", "-c", "user.name=t"];
    let mut commit = identity.to_vec();
    commit.extend(["commit", "-qm", "one"]);
    sh(&origin, "git", &commit);
    origin
}

/// A server that hands out `envelope` once, answers the runner's post of
/// the repository's files with `fill_reply`, and keeps what it was sent.
async fn server(envelope: Value, run: &str, fill_reply: Value) -> (String, Seen) {
    let queue = Arc::new(Mutex::new(vec![envelope].into_iter()));
    let fill_path = format!("/internal/runs/{run}/repository");
    fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        path if path == fill_path => (200, fill_reply.clone()),
        _ => (200, json!({})),
    })
    .await
}

/// Runs one turn of the fake agent, in a checkout of `repository` or, with
/// `None`, in a scratch directory with `"repository": null`.
async fn turn(tag: &str, repository: Option<Repository<'_>>) -> Turn {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let run = uuid::Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    fs::create_dir_all(&artifacts).unwrap();
    let log = artifacts.join("calls.log");
    // The tools live beside the data directory, not inside it: the sandbox
    // shows a program's directory, and that must not be the data's.
    let tools = root.join("tools");
    stand_ins(&tools.join("bin"), &log);
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", tools.join("bin").display()));
    let script = tools.join("fake-agent.sh");
    executable(
        &script,
        &format!(
            "#!/bin/sh\necho agent >> '{}'\necho changed > a.txt\necho done\n",
            log.display()
        ),
    );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let mut spec = json!({
        "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
        "agent_name": "Developer", "timeout_minutes": 1,
        "artifact_dir": artifacts, "input_path": data.join("input.json"),
    });
    let fill_reply = match repository {
        Some(repository) => {
            let origin = origin(&root, repository.files);
            let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
            let fields = json!({
                "repo_path": mirror, "clone_url": origin,
                "checkout_project_id": project, "issue_id": issue,
                "base_bookmark": "main", "attempt": 1,
                "issue": { "title": "Change a" },
                "repository": repository.section,
            });
            for (key, value) in fields.as_object().unwrap() {
                spec[key] = value.clone();
            }
            repository.fill_reply
        }
        None => {
            spec["checkout"] = json!("none");
            spec["repository"] = Value::Null;
            Value::Null
        }
    };
    let envelope = json!({
        "run": { "id": run },
        "spec": spec,
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    });
    let (base, seen) = server(envelope, &run, fill_reply).await;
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
    let calls = fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    Turn {
        calls,
        completion,
        recorded: posted_to(&seen, &format!("/internal/runs/{run}/repository")),
        checkout: contract::checkout_dir(&data, &project.to_string(), &issue),
        artifacts,
    }
}

/// The position of the first call that starts with `prefix`, failing with
/// the whole log when there is none.
fn position(turn: &Turn, prefix: &str) -> usize {
    turn.calls
        .iter()
        .position(|call| call.starts_with(prefix))
        .unwrap_or_else(|| panic!("no call starting {prefix:?} in {:#?}", turn.calls))
}

/// Done when 2: a repository with only a `Makefile`, the host environment
/// and `make deps` recorded as its setup runs `make deps` in the checkout
/// before the agent, and no `direnv` or `just` at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_makefile_repository_on_the_host_runs_its_recorded_setup_before_the_agent() {
    let turn = turn(
        "recorded-make-deps",
        Some(Repository {
            files: &[("Makefile", MAKEFILE)],
            section: json!({
                "environment": "host",
                "setup_command": "make deps",
                "format_command": "",
            }),
            fill_reply: Value::Null,
        }),
    )
    .await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    assert_eq!(
        turn.calls,
        ["make deps (Makefile here)", "agent"],
        "setup ran in the checkout, before the agent, and nothing else ran"
    );
    assert!(
        turn.recorded.is_empty(),
        "a repository with its commands recorded asks the server for nothing: {:?}",
        turn.recorded
    );
    assert_eq!(
        turn.completion["environment_files"],
        json!([]),
        "the host environment is defined by no file: {}",
        turn.completion
    );
}

/// Done when 3: a repository whose setup and format commands are both empty
/// starts no process for either, though its tree has a justfile and a
/// Makefile that would offer them, and the turn completes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repository_with_no_commands_runs_no_setup_and_no_format() {
    let turn = turn(
        "recorded-none",
        Some(Repository {
            files: &[("justfile", JUSTFILE), ("Makefile", MAKEFILE)],
            section: json!({
                "environment": "host",
                "setup_command": "",
                "format_command": "",
            }),
            fill_reply: Value::Null,
        }),
    )
    .await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    assert_eq!(turn.calls, ["agent"], "only the agent ran");
    assert!(turn.recorded.is_empty(), "{:?}", turn.recorded);
    assert!(
        turn.completion["commit"].is_string(),
        "the turn's work was committed: {}",
        turn.completion
    );
}

/// Done when 4: a setup command of several lines runs them in order and
/// stops at the first that fails; the run fails before the agent starts,
/// naming the command and the repository's setup as the problem.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setup_of_several_lines_stops_at_the_first_that_fails() {
    // The steps are written where the setup can write: the checkout.
    let setup = "echo one >> steps.log\nfalse\necho three >> steps.log";
    let turn = turn(
        "recorded-several-lines",
        Some(Repository {
            files: &[("Makefile", MAKEFILE)],
            section: json!({
                "environment": "host",
                "setup_command": setup,
                "format_command": "",
            }),
            fill_reply: Value::Null,
        }),
    )
    .await;
    let steps = fs::read_to_string(turn.checkout.join("steps.log")).unwrap_or_default();
    assert_eq!(
        steps,
        "one\n",
        "the first line ran and the third did not, in {}",
        turn.checkout.display()
    );
    assert_eq!(turn.completion["status"], "failed", "{}", turn.completion);
    let error = turn.completion["error"].as_str().unwrap_or_default();
    assert!(
        error.contains(setup),
        "the error names the command: {error}"
    );
    assert!(
        error.contains("repository's setup"),
        "the error names the repository's setup as the problem: {error}"
    );
    assert!(
        !turn.calls.iter().any(|call| call == "agent"),
        "the agent never started: {:?}",
        turn.calls
    );
}

/// Done when 5: a repository with a flake and a justfile, as every
/// repository was before commands were recorded. The runner posts the
/// files the server asks for, the server records `just setup` and
/// `just fmt`, and the turn then runs as before: the checkout gets its
/// `.envrc`, which is allowed, setup and format go through `direnv exec .`
/// around the agent, and the completion names the flake's files.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flake_and_justfile_repository_runs_as_before_through_the_flake() {
    let turn = turn(
        "recorded-flake",
        Some(Repository {
            files: &[("flake.nix", "{ }\n"), ("justfile", JUSTFILE)],
            section: json!({
                "environment": "flake",
                "setup_command": "",
                "format_command": "",
                "fill_from": ["justfile"],
            }),
            fill_reply: json!({
                "environment": "flake",
                "setup_command": "just setup",
                "format_command": "just fmt",
            }),
        }),
    )
    .await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );

    assert_eq!(turn.recorded.len(), 1, "the files were posted once");
    let posted = &turn.recorded[0];
    assert_eq!(posted["environment"], "flake", "{posted}");
    assert_eq!(
        posted["files"],
        json!({ "justfile": JUSTFILE }),
        "only the file the server asked for, as it is in the checkout"
    );

    let envrc = fs::read_to_string(turn.checkout.join(".envrc")).unwrap_or_default();
    assert_eq!(envrc, "use flake\n", "the checkout got its .envrc");
    let allowed = position(&turn, "direnv allow");
    let setup = position(&turn, "direnv exec . sh -e -c just setup");
    let ran_setup = position(&turn, "just setup");
    let agent = position(&turn, "agent");
    let format = position(&turn, "direnv exec . sh -e -c just fmt");
    let ran_format = position(&turn, "just fmt");
    assert!(
        allowed < setup && setup < ran_setup && ran_setup < agent,
        "allow, then setup, then the agent: {:#?}",
        turn.calls
    );
    assert!(
        agent < format && format < ran_format,
        "format after the agent: {:#?}",
        turn.calls
    );
    assert!(
        turn.artifacts.join("format.log").exists(),
        "the format command's output is kept in format.log"
    );

    let mut defining: Vec<String> = turn.completion["environment_files"]
        .as_array()
        .unwrap_or_else(|| panic!("no environment_files: {}", turn.completion))
        .iter()
        .filter_map(|file| file.as_str().map(str::to_string))
        .collect();
    defining.sort();
    assert_eq!(defining, [".envrc", "flake.lock", "flake.nix"]);
}

/// Done when 5, once the commands are recorded: the envelope carries them
/// and no `fill_from`, so the server is not asked again and they run as
/// recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recorded_flake_commands_run_without_asking_the_server() {
    let turn = turn(
        "recorded-flake-known",
        Some(Repository {
            files: &[("flake.nix", "{ }\n"), ("justfile", JUSTFILE)],
            section: json!({
                "environment": "flake",
                "setup_command": "just setup",
                "format_command": "just fmt",
            }),
            fill_reply: Value::Null,
        }),
    )
    .await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    assert!(turn.recorded.is_empty(), "{:?}", turn.recorded);
    let setup = position(&turn, "direnv exec . sh -e -c just setup");
    let agent = position(&turn, "agent");
    let format = position(&turn, "direnv exec . sh -e -c just fmt");
    assert!(setup < agent && agent < format, "{:#?}", turn.calls);
}

/// A repository whose environment is not recorded yet is detected at the
/// checkout: with no `flake.nix` it is the host, and the runner says so
/// when it posts the files, of which there are none to send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unrecorded_repository_without_a_flake_is_detected_as_the_host() {
    let turn = turn(
        "recorded-detect-host",
        Some(Repository {
            files: &[("Makefile", MAKEFILE)],
            section: json!({
                "environment": null,
                "setup_command": "",
                "format_command": "",
                "fill_from": ["justfile"],
            }),
            fill_reply: json!({
                "environment": "host",
                "setup_command": "make deps",
                "format_command": "",
            }),
        }),
    )
    .await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    assert_eq!(turn.recorded.len(), 1, "the runner posted once");
    assert_eq!(
        turn.recorded[0]["environment"], "host",
        "{}",
        turn.recorded[0]
    );
    assert_eq!(
        turn.recorded[0]["files"],
        json!({}),
        "a file that is not there is left out"
    );
    assert_eq!(
        turn.calls,
        ["make deps (Makefile here)", "agent"],
        "the commands the server replied with are the ones run"
    );
}

/// Done when 6: a run with no repository works in its scratch directory
/// through the host environment: no setup, no format, no `direnv`, and
/// nothing is posted about a repository.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_with_no_repository_starts_no_setup_format_or_direnv() {
    let turn = turn("recorded-repo-less", None).await;
    assert_eq!(
        turn.completion["status"], "succeeded",
        "{}",
        turn.completion
    );
    assert_eq!(turn.calls, ["agent"], "only the agent ran");
    assert!(turn.recorded.is_empty(), "{:?}", turn.recorded);
}
