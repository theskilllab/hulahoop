//! The fetch job of a linked repository that has no commits creates its base
//! branch with one empty commit, and never pushes to a repository that has any.

use super::concurrent_runs::{fake_server_with_status, posted_to, temp_root, Seen};
use super::{contract, Executor};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

/// The id and slug of the GitHub app the first commit is made as.
const APP_ID: &str = "5834164";
const APP_SLUG: &str = "hulahoop-dev";

/// Runs `git` in `dir` and returns its trimmed stdout, or its stderr as the
/// error.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// A bare git repository with no commits at all.
fn empty_bare(root: &Path) -> PathBuf {
    let origin = root.join("origin.git");
    fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "--bare", "-b", "main"]).unwrap();
    origin
}

/// Commits `file` on `branch` of `origin` from a scratch clone, as someone
/// other than Hulahoop.
fn commit_from_elsewhere(root: &Path, origin: &Path, branch: &str, file: Option<&str>) {
    let work = root.join(format!("elsewhere-{}", Uuid::now_v7()));
    fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q", "-b", branch]).unwrap();
    let mut commit = vec![
        "-c",
        "user.email=someone@example.test",
        "-c",
        "user.name=someone",
        "commit",
        "-qm",
        "from elsewhere",
    ];
    match file {
        Some(name) => {
            fs::write(work.join(name), "text\n").unwrap();
            git(&work, &["add", "-A"]).unwrap();
        }
        None => commit.push("--allow-empty"),
    }
    git(&work, &commit).unwrap();
    let target = format!("HEAD:refs/heads/{branch}");
    git(&work, &["push", "-q", origin.to_str().unwrap(), &target]).unwrap();
}

/// An executor whose server keeps what it was sent, and the data directory.
async fn executor(root: &Path) -> (Executor, Seen, PathBuf) {
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let (base, seen) = fake_server_with_status(|_, _| (200, json!({}))).await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    (Executor::new(client, data.clone()), seen, data)
}

/// A `fetch` job of repository `repo` from `origin` with base `base`.
fn fetch_job(data: &Path, repo: Uuid, origin: &Path, base: &str) -> (Uuid, Value) {
    let job = Uuid::now_v7();
    let envelope = json!({
        "job": { "id": job },
        "spec": {
            "job_id": job,
            "kind": "fetch",
            "repo_id": repo,
            "repo_path": contract::mirror_dir(data, &repo),
            "clone_url": origin,
            "clone_token": null,
            "commit_app_id": APP_ID,
            "commit_app_slug": APP_SLUG,
            "base_bookmark": base,
            "base_revision": null,
            "data_dir": data,
            "reference": false,
            "payload": {},
        },
    });
    (job, envelope)
}

/// Runs one fetch job and returns what it reported to the server.
async fn fetch(
    executor: &Executor,
    seen: &Seen,
    data: &Path,
    repo: Uuid,
    origin: &Path,
    base: &str,
) -> Value {
    let (job, envelope) = fetch_job(data, repo, origin, base);
    executor.run_job(envelope).await.unwrap();
    posted_to(seen, &format!("/internal/jobs/{job}/complete"))
        .into_iter()
        .next()
        .expect("the fetch completed")
}

/// The commits on `branch` of `origin`, newest first.
fn commits_on(origin: &Path, branch: &str) -> Vec<String> {
    git(origin, &["rev-list", &format!("refs/heads/{branch}")])
        .map(|list| list.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// git's empty tree.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_repository_gets_its_base_with_one_empty_commit() {
    let root = temp_root("first-commit-empty");
    let origin = empty_bare(&root);
    let (executor, seen, data) = executor(&root).await;

    let body = fetch(&executor, &seen, &data, Uuid::now_v7(), &origin, "main").await;

    assert!(body["error"].is_null(), "the fetch failed: {body}");
    let commits = commits_on(&origin, "main");
    assert_eq!(commits.len(), 1, "main should hold one commit: {commits:?}");
    let commit = &commits[0];
    assert_eq!(
        git(&origin, &["rev-parse", &format!("{commit}^{{tree}}")]).unwrap(),
        EMPTY_TREE
    );
    assert_eq!(
        git(&origin, &["log", "-1", "--format=%B", commit]).unwrap(),
        "Initial commit"
    );
    assert!(
        git(
            &origin,
            &["rev-parse", "--verify", "-q", &format!("{commit}^")]
        )
        .is_err(),
        "the first commit has a parent"
    );
    let name = hulahoop_core::commit_name(Some(APP_SLUG), None);
    let email = hulahoop_core::commit_email(Some(APP_ID), Some(APP_SLUG), None);
    let who = format!("{name} <{email}>");
    assert_eq!(
        git(&origin, &["log", "-1", "--format=%an <%ae>", commit]).unwrap(),
        who
    );
    assert_eq!(
        git(&origin, &["log", "-1", "--format=%cn <%ce>", commit]).unwrap(),
        who
    );
    assert_eq!(body["result"]["base_revision"], json!(commit), "{body}");
    assert_eq!(body["result"]["empty"], json!(true), "{body}");
    let _ = fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_base_created_is_the_repositorys_own_base() {
    let root = temp_root("first-commit-trunk");
    let origin = empty_bare(&root);
    let (executor, seen, data) = executor(&root).await;

    let body = fetch(&executor, &seen, &data, Uuid::now_v7(), &origin, "trunk").await;

    assert!(body["error"].is_null(), "the fetch failed: {body}");
    assert_eq!(commits_on(&origin, "trunk").len(), 1);
    assert!(
        commits_on(&origin, "main").is_empty(),
        "main was created too"
    );
    let _ = fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_fetch_adds_no_commit() {
    let root = temp_root("first-commit-twice");
    let origin = empty_bare(&root);
    let (executor, seen, data) = executor(&root).await;
    let repo = Uuid::now_v7();

    let first = fetch(&executor, &seen, &data, repo, &origin, "main").await;
    let second = fetch(&executor, &seen, &data, repo, &origin, "main").await;

    assert!(
        second["error"].is_null(),
        "the second fetch failed: {second}"
    );
    assert_eq!(commits_on(&origin, "main").len(), 1);
    assert_eq!(
        second["result"]["base_revision"],
        first["result"]["base_revision"]
    );
    assert_eq!(second["result"]["empty"], json!(true), "{second}");
    let _ = fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repository_with_a_commit_on_its_base_is_not_pushed_to() {
    let root = temp_root("first-commit-has-one");
    let origin = empty_bare(&root);
    commit_from_elsewhere(&root, &origin, "main", Some("a.txt"));
    let before = commits_on(&origin, "main");
    let (executor, seen, data) = executor(&root).await;

    let body = fetch(&executor, &seen, &data, Uuid::now_v7(), &origin, "main").await;

    assert!(body["error"].is_null(), "the fetch failed: {body}");
    assert_eq!(commits_on(&origin, "main"), before);
    assert_eq!(body["result"]["base_revision"], json!(before[0]));
    assert_eq!(body["result"]["empty"], json!(false), "{body}");
    let _ = fs::remove_dir_all(root);
}

/// "Empty" is about files, not about who made the commit: a base whose only
/// commit is someone else's empty one is reported empty and left alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_base_whose_only_commit_has_no_files_is_reported_empty_and_not_pushed_to() {
    let root = temp_root("first-commit-their-empty");
    let origin = empty_bare(&root);
    commit_from_elsewhere(&root, &origin, "main", None);
    let before = commits_on(&origin, "main");
    let (executor, seen, data) = executor(&root).await;

    let body = fetch(&executor, &seen, &data, Uuid::now_v7(), &origin, "main").await;

    assert!(body["error"].is_null(), "the fetch failed: {body}");
    assert_eq!(commits_on(&origin, "main"), before);
    assert_eq!(body["result"]["empty"], json!(true), "{body}");
    let _ = fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repository_with_commits_only_on_another_branch_is_not_pushed_to() {
    let root = temp_root("first-commit-other-branch");
    let origin = empty_bare(&root);
    commit_from_elsewhere(&root, &origin, "develop", Some("a.txt"));
    let (executor, seen, data) = executor(&root).await;

    let body = fetch(&executor, &seen, &data, Uuid::now_v7(), &origin, "main").await;

    let error = body["error"].as_str().unwrap_or_default();
    assert!(error.contains("bookmark main does not exist"), "{body}");
    assert!(commits_on(&origin, "main").is_empty(), "main was created");
    let _ = fs::remove_dir_all(root);
}

/// The mirror was cloned while the repository was empty; someone then pushed
/// its first commit. The fetch must not add a second root.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_commit_from_elsewhere_after_the_clone_gets_no_second_root() {
    let root = temp_root("first-commit-raced");
    let origin = empty_bare(&root);
    let (executor, seen, data) = executor(&root).await;
    let repo = Uuid::now_v7();
    let mirror = contract::mirror_dir(&data, &repo);
    fs::create_dir_all(mirror.parent().unwrap()).unwrap();
    let cloned = Command::new("jj")
        .args(["git", "clone", "--colocate"])
        .arg(&origin)
        .arg(&mirror)
        .output()
        .expect("jj runs");
    assert!(
        cloned.status.success(),
        "{}",
        String::from_utf8_lossy(&cloned.stderr)
    );
    commit_from_elsewhere(&root, &origin, "main", Some("a.txt"));
    let theirs = commits_on(&origin, "main");

    let body = fetch(&executor, &seen, &data, repo, &origin, "main").await;

    assert!(body["error"].is_null(), "the fetch failed: {body}");
    assert_eq!(commits_on(&origin, "main"), theirs);
    assert_eq!(body["result"]["base_revision"], json!(theirs[0]));
    assert_eq!(body["result"]["empty"], json!(false), "{body}");
    let _ = fs::remove_dir_all(root);
}

/// git refuses a push to the branch a non-bare repository has checked out.
/// The fetch fails with the base's name and git's reason, and nothing is made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_push_fails_the_fetch_with_the_reason() {
    let root = temp_root("first-commit-refused");
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]).unwrap();
    let (executor, seen, data) = executor(&root).await;

    let body = fetch(&executor, &seen, &data, Uuid::now_v7(), &origin, "main").await;

    let error = body["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("This repository is empty and `main` could not be created: "),
        "{body}"
    );
    assert!(
        error.contains("checked out"),
        "git's reason is missing: {body}"
    );
    assert!(commits_on(&origin, "main").is_empty(), "main was created");
    let _ = fs::remove_dir_all(root);
}
