//! Migration 0051: what a repository recorded before recordings were kept
//! is marked as recorded by the upgrade, naming nobody.

use crate::db::Db;
use crate::services::RepoService;
use hulahoop_core::contract;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

/// The first migration that keeps who recorded a value.
const RECORDINGS_FROM: i64 = 51;

#[tokio::test]
async fn a_repository_recorded_before_0051_has_three_upgrade_recordings() {
    let directory =
        env::temp_dir().join(format!("hulahoop-recordings-backfill-{}", Uuid::now_v7()));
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
        .filter(|migration| migration.version < RECORDINGS_FROM)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    before.run(&pool).await.unwrap();
    let (workspace, project) = (Uuid::now_v7(), Uuid::now_v7());
    let (recorded, unrecorded) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into workspaces (id, name, slug, created_at) values (?, 'Old', 'old', '2026-01-01T00:00:00Z')")
        .bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?, ?, 'Old', '2026-01-01T00:00:00Z')")
        .bind(project).bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, environment, setup_command, format_command, commands_recorded_at) values (?, ?, 'old', '/tmp/old', '1', '2026-01-01T00:00:00Z', 'host', 'just setup', 'just fmt', '2026-12-03T00:00:00Z')")
        .bind(recorded).bind(project).execute(&pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?, ?, 'new', '/tmp/new', '1', '2026-01-01T00:00:00Z')")
        .bind(unrecorded).bind(project).execute(&pool).await.unwrap();
    pool.close().await;

    let db = Db::open(&directory).await.unwrap();
    let repos = RepoService::new(&db);
    let recordings = repos.recordings(recorded).await.unwrap();
    let mut fields: Vec<String> = recordings
        .iter()
        .map(|recording| recording.field.to_string())
        .collect();
    fields.sort();
    assert_eq!(fields, ["environment", "format", "setup"]);
    for recording in &recordings {
        assert_eq!(recording.set_by, "upgrade");
        assert_eq!(recording.person, None);
        assert_eq!(recording.agent, None);
        assert_eq!(recording.run_id, None);
    }
    assert!(repos.recordings(unrecorded).await.unwrap().is_empty());
    db.pool.close().await;
    let _ = fs::remove_dir_all(directory);
}
