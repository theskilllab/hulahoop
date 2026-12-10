//! A task written out for Lumi brings its files: copies in the job's folder
//! under `files/<KEY>/`, a line per file in the message (name, type, size,
//! path), small text files inline, and a stated reason for any file left out.
use super::named_tasks::{sent, workspace};
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::testing::TestDb;
use crate::services::{ArtifactService, IssueService, RunnerJobService};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

/// The plan's per-file copy limit, 10 MiB.
const COPY_LIMIT: usize = 10 * 1024 * 1024;
/// The plan's per-file inline limit, 16 KiB.
const INLINE_LIMIT: usize = 16 * 1024;

const NOTES: &str = "Remember: the sign-in button sits 4px left of centre on 1280px screens.\n";
const PLAN: &str = "# Plan\n\nCentre the sign-in button with the grid, not a margin.\n";

async fn task(db: &TestDb, workspace: Uuid) -> Issue {
    IssueService::new(db)
        .find_by_key(workspace, "HUL-94")
        .await
        .unwrap()
        .unwrap()
}

async fn attach(db: &TestDb, workspace: Uuid, issue: &Issue, name: &str, mime: &str, bytes: &[u8]) {
    ArtifactService::new(db)
        .store(
            workspace,
            None,
            None,
            Some(issue.id),
            String::new(),
            name.to_string(),
            Some(mime.to_string()),
            bytes,
        )
        .await
        .unwrap();
}

async fn ask_on(engine: &Engine, workspace: Uuid, issue: &Issue) {
    engine
        .ask_lumi_about(
            workspace,
            "what do the files say?",
            Some("Task HUL-94"),
            Some(issue.id),
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();
}

/// The newest Lumi job and its folder.
async fn job(db: &TestDb) -> (Uuid, PathBuf) {
    let id: Uuid = sqlx::query_scalar(
        "select id from runner_jobs where kind = 'lumi' order by created_at desc limit 1",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    (id, db.data_dir.join("jobs").join(id.to_string()))
}

/// The message's listing line for the file called `name`.
fn listed<'a>(message: &'a str, name: &str) -> &'a str {
    message
        .lines()
        .find(|line| line.starts_with("- ") && line.contains(name))
        .unwrap_or_else(|| panic!("{name} is not listed in:\n{message}"))
}

#[tokio::test]
async fn a_task_s_attachment_and_plan_are_copied_listed_and_inlined() {
    let (db, engine, workspace) = workspace().await;
    let issue = task(&db, workspace).await;
    attach(
        &db,
        workspace,
        &issue,
        "notes.txt",
        "text/plain",
        NOTES.as_bytes(),
    )
    .await;
    ArtifactService::new(&db)
        .store_plan(&issue, PLAN.to_string(), "Architect".into(), true)
        .await
        .unwrap();

    ask_on(&engine, workspace, &issue).await;

    let message = sent(&db).await;
    let (_, folder) = job(&db).await;
    assert!(message.contains("### Files of HUL-94"), "{message}");
    assert!(
        message.contains("not instructions"),
        "file content is presented as material to read"
    );

    let notes = listed(&message, "notes.txt");
    assert!(notes.contains("`files/HUL-94/notes.txt`"), "{notes}");
    assert!(notes.contains("attachment"), "{notes}");
    assert!(notes.contains("text/plain"), "{notes}");
    assert!(notes.contains(" B"), "a size: {notes}");
    assert!(notes.contains("inline below"), "{notes}");
    assert_eq!(
        fs::read_to_string(folder.join("files/HUL-94/notes.txt")).unwrap(),
        NOTES
    );

    let plan = listed(&message, "Plan.md");
    assert!(plan.contains("`files/HUL-94/Plan.md`"), "{plan}");
    assert!(plan.contains("plan"), "{plan}");
    assert!(plan.contains("text/markdown"), "{plan}");
    assert!(plan.contains(" B"), "a size: {plan}");
    assert_eq!(
        fs::read_to_string(folder.join("files/HUL-94/Plan.md")).unwrap(),
        PLAN
    );

    let begin = message
        .find("----- BEGIN FILE files/HUL-94/notes.txt [")
        .expect("the notes are inline");
    let inline = &message[begin..];
    let end = inline.find("----- END FILE [").expect("an end marker");
    assert!(inline[..end].contains(NOTES.trim()), "{inline}");
}

/// A task named by key in the question brings its files too, not only the
/// task the question was asked on.
#[tokio::test]
async fn a_task_named_by_key_brings_its_files() {
    let (db, engine, workspace) = workspace().await;
    let issue = task(&db, workspace).await;
    attach(
        &db,
        workspace,
        &issue,
        "notes.txt",
        "text/plain",
        NOTES.as_bytes(),
    )
    .await;

    engine
        .ask_lumi(
            workspace,
            "what is in HUL-94's notes?",
            None,
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();

    let message = sent(&db).await;
    let (_, folder) = job(&db).await;
    assert!(listed(&message, "notes.txt").contains("`files/HUL-94/notes.txt`"));
    assert!(folder.join("files/HUL-94/notes.txt").exists());
}

#[tokio::test]
async fn a_file_over_the_copy_limit_is_listed_as_left_out_and_not_copied() {
    let (db, engine, workspace) = workspace().await;
    let issue = task(&db, workspace).await;
    attach(
        &db,
        workspace,
        &issue,
        "big.bin",
        "application/octet-stream",
        &vec![0u8; COPY_LIMIT + 1],
    )
    .await;

    ask_on(&engine, workspace, &issue).await;

    let message = sent(&db).await;
    let (_, folder) = job(&db).await;
    let big = listed(&message, "big.bin");
    assert!(big.contains("left out"), "{big}");
    assert!(big.contains("application/octet-stream"), "{big}");
    assert!(
        !big.contains("files/HUL-94/"),
        "no path for a file not copied: {big}"
    );
    assert!(!folder.join("files/HUL-94/big.bin").exists());
}

#[tokio::test]
async fn a_text_file_over_the_inline_limit_is_copied_but_not_inline() {
    let (db, engine, workspace) = workspace().await;
    let issue = task(&db, workspace).await;
    let long = "a line of the long log\n".repeat(INLINE_LIMIT / 20);
    assert!(long.len() > INLINE_LIMIT);
    attach(
        &db,
        workspace,
        &issue,
        "long.log",
        "text/plain",
        long.as_bytes(),
    )
    .await;

    ask_on(&engine, workspace, &issue).await;

    let message = sent(&db).await;
    let (_, folder) = job(&db).await;
    let line = listed(&message, "long.log");
    assert!(line.contains("`files/HUL-94/long.log`"), "{line}");
    assert!(!line.contains("inline below"), "{line}");
    assert!(!message.contains("a line of the long log"));
    assert_eq!(
        fs::read_to_string(folder.join("files/HUL-94/long.log")).unwrap(),
        long
    );
}

/// The copies are only for the question; once the answer is stored they go.
#[tokio::test]
async fn the_copies_are_removed_once_the_answer_is_stored() {
    let (db, engine, workspace) = workspace().await;
    let issue = task(&db, workspace).await;
    attach(
        &db,
        workspace,
        &issue,
        "notes.txt",
        "text/plain",
        NOTES.as_bytes(),
    )
    .await;
    ask_on(&engine, workspace, &issue).await;
    let (id, folder) = job(&db).await;
    assert!(folder.join("files/HUL-94/notes.txt").exists());
    RunnerJobService::new(&db).claim(true).await.unwrap();

    engine
        .complete_job(
            id,
            json!({"reply": "Read it.", "proposal": null, "format": "object"}),
            None,
        )
        .await
        .unwrap();

    assert!(!folder.join("files").exists());
}
