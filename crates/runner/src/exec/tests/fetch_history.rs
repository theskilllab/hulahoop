//! The fetch job reports the base's line and the mirror's tags as `history`,
//! and leaves it out when the base it fetched is behind the recorded one.

use super::concurrent_runs::{fake_server_with_status, posted_to, temp_root, Seen};
use super::{contract, Executor};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .expect("the tool runs");
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A git origin whose `main` has two commits, the first tagged `v0.1.0`.
/// Returns the origin and its commits, oldest first.
fn origin(root: &Path) -> (PathBuf, Vec<String>) {
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    let git = |args: &[&str]| {
        let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t"];
        all.extend_from_slice(args);
        run(&origin, "git", &all)
    };
    git(&["init", "-q", "-b", "main"]);
    for name in ["first", "second"] {
        fs::write(origin.join(format!("{name}.txt")), "text\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", name]);
    }
    let commits = git(&["rev-list", "--reverse", "main"]);
    let commits: Vec<String> = commits.lines().map(str::to_string).collect();
    git(&["tag", "v0.1.0", &commits[0]]);
    (origin, commits)
}

/// Runs one fetch job of `repo` with `base_revision` recorded and returns
/// what it reported to the server.
async fn fetch(root: &Path, origin: &Path, repo: Uuid, recorded: Option<&str>) -> Value {
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let (base, seen): (String, Seen) = fake_server_with_status(|_, _| (200, json!({}))).await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let job = Uuid::now_v7();
    let envelope = json!({
        "job": { "id": job },
        "spec": {
            "job_id": job,
            "kind": "fetch",
            "repo_id": repo,
            "repo_path": contract::mirror_dir(&data, &repo),
            "clone_url": origin,
            "clone_token": null,
            "base_bookmark": "main",
            "base_revision": recorded,
            "history_head": null,
            "data_dir": data,
            "reference": false,
            "payload": {},
        },
    });
    executor.run_job(envelope).await.unwrap();
    posted_to(&seen, &format!("/internal/jobs/{job}/complete"))
        .into_iter()
        .next()
        .expect("the fetch completed")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fetch_reports_the_whole_line_and_the_tags() {
    let root = temp_root("fetch-history");
    let (origin, commits) = origin(&root);

    let body = fetch(&root, &origin, Uuid::now_v7(), None).await;

    assert!(body["error"].is_null(), "the fetch failed: {body}");
    let history = &body["result"]["history"];
    assert_eq!(history["from"], json!(1), "{body}");
    assert_eq!(history["commits"], json!(commits));
    assert_eq!(history["tags"][0]["name"], json!("v0.1.0"));
    assert_eq!(history["tags"][0]["revision"], json!(commits[0]));
    let _ = fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fetch_behind_the_recorded_base_reports_no_history() {
    let root = temp_root("fetch-history-behind");
    let (origin, commits) = origin(&root);
    let repo = Uuid::now_v7();
    fetch(&root, &origin, repo, None).await;
    let mirror = contract::mirror_dir(&root.join("data"), &repo);
    run(
        &mirror,
        "jj",
        &["new", &commits[1], "-m", "landed, not pushed"],
    );
    let landed = run(
        &mirror,
        "jj",
        &["log", "--no-graph", "-r", "@", "-T", "commit_id"],
    );

    let body = fetch(&root, &origin, repo, Some(&landed)).await;

    assert!(body["error"].is_null(), "the fetch failed: {body}");
    assert_eq!(body["result"]["behind"], json!(true), "{body}");
    assert!(body["result"].get("history").is_none(), "{body}");
    let _ = fs::remove_dir_all(root);
}
