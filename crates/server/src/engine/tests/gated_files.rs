//! Which changed files flag a run for the person approving it: those that
//! define the repository's environment, as the runner names them, and those
//! the repository's recorded commands name. A file's name alone flags
//! nothing.

use super::*;
use crate::db::Db;
use crate::services::repos::onboarding::Found;
use crate::services::RepoService;
use chrono::Utc;
use hulahoop_core::diff;
use std::path::PathBuf;
use std::{env, fs};

fn patch(path: &str) -> String {
    format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-a\n+b\n")
}

/// An engine with one repository whose commands name `command_files`.
async fn engine(command_files: &[&str]) -> (Engine, Uuid, PathBuf) {
    let directory = env::temp_dir().join(format!("hulahoop-gated-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Gate',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'app','/srv/app','1',?)")
        .bind(repo).bind(project).bind(now)
        .execute(&db.pool).await.unwrap();
    let run = run_in(&db, workspace, project, repo).await;
    let found = Found {
        environment: "host".into(),
        setup: "make deps".into(),
        format: String::new(),
        files: command_files.iter().map(|file| file.to_string()).collect(),
    };
    RepoService::new(&db)
        .record_found(repo, &found, run)
        .await
        .unwrap();
    (Engine::new(db), repo, directory)
}

/// A running run in `repo`, the one that records its commands.
async fn run_in(db: &Db, workspace: Uuid, project: Uuid, repo: Uuid) -> Uuid {
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','fake','fake',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,'GAT-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(project).bind(repo).bind(now).bind(now)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp/none','running','fake',?)")
        .bind(run).bind(issue).bind(repo).bind(agent).bind(now)
        .execute(&db.pool).await.unwrap();
    run
}

async fn flagged(engine: &Engine, repo: Option<Uuid>, environment: &[&str], changed: &str) -> bool {
    let environment: Vec<String> = environment.iter().map(|file| file.to_string()).collect();
    let gated = engine.gated_files(repo, &environment).await.unwrap();
    diff::classify(&patch(changed), &gated)
        .flags
        .contains(&RunFlag::TouchedContract)
}

#[tokio::test]
async fn a_file_the_commands_name_is_flagged_and_no_other() {
    let (engine, repo, directory) = engine(&["Makefile"]).await;
    assert!(flagged(&engine, Some(repo), &[], "Makefile").await);
    assert!(!flagged(&engine, Some(repo), &[], "justfile").await);
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn an_environment_file_is_flagged_only_when_the_runner_names_it() {
    let (engine, repo, directory) = engine(&[]).await;
    assert!(
        flagged(
            &engine,
            Some(repo),
            &["flake.nix", "flake.lock", ".envrc"],
            "flake.nix"
        )
        .await
    );
    assert!(!flagged(&engine, Some(repo), &[], "flake.nix").await);
    assert!(!flagged(&engine, None, &[], "flake.nix").await);
    assert!(!flagged(&engine, Some(repo), &[], "Makefile").await);
    let _ = fs::remove_dir_all(directory);
}
