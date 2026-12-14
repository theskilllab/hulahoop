//! Acceptance tests for "Moving a task to Done does what Merge does": a move
//! to Done checks the pull request and records the merge, whichever control a
//! person uses. Each test runs against its own fake GitHub (see
//! `pulls/tests`), reached through `engine.github_api`.

use crate::model::Issue;
use crate::pulls::tests::{pull_json, world, World, GOOD};
use crate::services::{CommentService, IssueService};
use chrono::{DateTime, Utc};
use hulahoop_core::IssueStatus;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use uuid::Uuid;

mod family;
mod merge;
mod not_in_review;
mod repair;
mod unpublished;

/// The revision the fake GitHub names for a merged pull request.
const MERGE_SHA: &str = "feedfacecafe0123456789";
/// When the fake GitHub says the pull request merged.
const MERGED_AT: &str = "2026-01-03T00:00:00Z";
/// The base the repository had before any merge in these tests.
const OLD_BASE: &str = "0123456789abcdef0000";

/// [`MERGED_AT`] as the task records it.
fn merged_time() -> DateTime<Utc> {
    MERGED_AT.parse().unwrap()
}

static NUMBER: AtomicI64 = AtomicI64::new(100);

/// A pull request GitHub reports as merged into [`MERGE_SHA`].
fn merged_pull(number: i64) -> Value {
    let mut pull = pull_json(number, "hulahoop-dev[bot]", &format!("head{number}"));
    pull["state"] = json!("closed");
    pull["merged"] = json!(true);
    pull["merged_at"] = json!(MERGED_AT);
    // Recent, so a sync keeps it in the cache.
    pull["closed_at"] = json!(Utc::now().to_rfc3339());
    pull["merge_commit_sha"] = json!(MERGE_SHA);
    pull
}

/// A pull request GitHub reports as still open.
fn open_pull(number: i64) -> Value {
    pull_json(number, "hulahoop-dev[bot]", &format!("head{number}"))
}

/// A world with a person's token stored and the repository at [`OLD_BASE`].
async fn signed_in() -> World {
    let world = world().await;
    world.engine.set_github_token(GOOD).await.unwrap();
    sqlx::query("update repos set base_revision = ? where id = ?")
        .bind(OLD_BASE)
        .bind(world.repo)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    world
}

/// A task of the world's repository in `status`, with pull request `pr`
/// when one is given. Each task gets its own key.
async fn task(world: &World, status: &str, pr: Option<i64>) -> Uuid {
    let id = Uuid::now_v7();
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, pr_number, created_at, updated_at) values (?,?,?,?,?,?,'Task',?,?,?,?)")
        .bind(id).bind(world.workspace).bind(world.project).bind(world.repo)
        .bind(format!("WID-{number}")).bind(number).bind(status).bind(pr).bind(&now).bind(&now)
        .execute(&world.engine.db.pool).await.unwrap();
    id
}

/// A task of the project with no repository.
async fn repo_less_task(world: &World, status: &str) -> Uuid {
    let id = task(world, status, None).await;
    sqlx::query("update issues set repo_id = null where id = ?")
        .bind(id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    id
}

fn put_pull(world: &World, pull: Value) {
    world.fake.lock().unwrap().pulls.push(pull);
}

fn reads_of(world: &World, number: i64) -> usize {
    world
        .fake
        .lock()
        .unwrap()
        .pull_reads
        .get(&number)
        .copied()
        .unwrap_or(0)
}

async fn get(world: &World, issue: Uuid) -> Issue {
    IssueService::new(&world.engine.db)
        .get(issue)
        .await
        .unwrap()
}

async fn base_of(world: &World) -> Option<String> {
    sqlx::query_scalar("select base_revision from repos where id = ?")
        .bind(world.repo)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap()
}

/// The kinds of the runner jobs queued for the world's repository.
async fn jobs(world: &World) -> Vec<String> {
    sqlx::query_scalar("select kind from runner_jobs where repo_id = ? order by created_at, rowid")
        .bind(world.repo)
        .fetch_all(&world.engine.db.pool)
        .await
        .unwrap()
}

async fn comments(world: &World, issue: Uuid) -> Vec<String> {
    CommentService::new(&world.engine.db)
        .thread(issue, false)
        .await
        .unwrap()
        .into_iter()
        .map(|comment| comment.body)
        .collect()
}

/// The actor of the newest status event that moved the task to Done.
async fn done_event_actor(world: &World, issue: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("select actor_id from issue_events where issue_id = ? and kind = 'status' and to_status = 'done' order by created_at desc, rowid desc limit 1")
        .bind(issue)
        .fetch_optional(&world.engine.db.pool)
        .await
        .unwrap()
        .flatten()
}

/// What the Merge button leaves after a merge GitHub made: the task Done
/// with GitHub's time and revision, the repository's base at the merge,
/// the comment, and a fetch queued for the mirror.
async fn assert_merge_recorded(world: &World, issue: Uuid) {
    let task = get(world, issue).await;
    assert_eq!(task.status, "done");
    assert_eq!(task.merged_at, Some(merged_time()));
    assert_eq!(task.merge_revision.as_deref(), Some(MERGE_SHA));
    assert_eq!(base_of(world).await.as_deref(), Some(MERGE_SHA));
    let said = comments(world, issue).await;
    assert!(
        said.iter()
            .any(|body| body.starts_with("Merged as feedfacecafe on github")),
        "{said:?}"
    );
    assert!(jobs(world).await.iter().any(|kind| kind == "fetch"));
}

/// What a refused move leaves: the task where it was, nothing recorded.
async fn assert_nothing_written(world: &World, issue: Uuid, status: &str, jobs_before: usize) {
    let task = get(world, issue).await;
    assert_eq!(task.status, status);
    assert_eq!(task.merged_at, None);
    assert_eq!(task.merge_revision, None);
    assert_eq!(base_of(world).await.as_deref(), Some(OLD_BASE));
    assert!(
        comments(world, issue).await.is_empty(),
        "{:?}",
        comments(world, issue).await
    );
    assert_eq!(jobs(world).await.len(), jobs_before);
}

/// A person's move to Done, as the board, the status menu, the Inbox pane,
/// the person tool and Lumi make it.
async fn move_to_done(world: &World, issue: Uuid, actor: Option<Uuid>) -> anyhow::Result<Issue> {
    world
        .engine
        .move_declared_as(issue, IssueStatus::Done, actor)
        .await
}

async fn owner(world: &World) -> Uuid {
    world.engine.db.local_user_id().await.unwrap()
}
