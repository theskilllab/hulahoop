//! Migration 0050: every repository added before it ran through its flake,
//! so it records the flake; its commands stay unrecorded until a run fills
//! them.

use crate::db::Db;
use crate::services::RepoService;
use hulahoop_core::contract;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

/// The first migration that records a repository's environment.
const ENVIRONMENT_FROM: i64 = 50;

#[tokio::test]
async fn a_repository_from_before_0050_records_the_flake_and_no_commands() {
    let directory = env::temp_dir().join(format!("hulahoop-env-backfill-{}", Uuid::now_v7()));
    fs::create_dir_all(&directory).unwrap();
    let options = SqliteConnectOptions::from_str(&format!(
        "sqlite://{}",
        contract::database_file(&directory).display()
    ))
    .unwrap()
    .create_if_missing(true)
    .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = before
        .migrations
        .iter()
        .filter(|migration| migration.version < ENVIRONMENT_FROM)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    before.run(&pool).await.unwrap();
    let (workspace, project, repo) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into workspaces (id, name, slug, created_at) values (?, 'Old', 'old', '2026-01-01T00:00:00Z')")
        .bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?, ?, 'Old', '2026-01-01T00:00:00Z')")
        .bind(project).bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?, ?, 'old', '/tmp/old', '1', '2026-01-01T00:00:00Z')")
        .bind(repo).bind(project).execute(&pool).await.unwrap();
    pool.close().await;

    let db = Db::open(&directory).await.unwrap();
    let recorded = RepoService::new(&db).get(repo).await.unwrap();
    assert_eq!(recorded.environment.as_deref(), Some("flake"));
    assert_eq!(recorded.setup_command, "");
    assert_eq!(recorded.commands_recorded_at, None);
    db.pool.close().await;
    let _ = fs::remove_dir_all(directory);
}
