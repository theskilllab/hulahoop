//! Migration 0054: the table of recordings is rebuilt so it admits the cache
//! variables, and every recording made before it is kept.

use crate::db::Db;
use crate::services::repos::settings::Edit;
use crate::services::RepoService;
use hulahoop_core::contract;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

/// The migration that adds tool folders and cache variables.
const TOOL_FOLDERS_FROM: i64 = 54;

#[tokio::test]
async fn every_recording_made_before_0054_is_kept_and_cache_variables_can_be_recorded() {
    let directory = env::temp_dir().join(format!("hulahoop-tool-folders-{}", Uuid::now_v7()));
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
        .filter(|migration| migration.version < TOOL_FOLDERS_FROM)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    before.run(&pool).await.unwrap();
    let (workspace, project, repo, user) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    sqlx::query("insert into workspaces (id, name, slug, created_at) values (?, 'Old', 'old', '2026-01-01T00:00:00Z')")
        .bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?, ?, 'Old', '2026-01-01T00:00:00Z')")
        .bind(project).bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into users (id, name, email, created_at) values (?, 'Reza', null, '2026-01-01T00:00:00Z')")
        .bind(user).execute(&pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, environment, setup_command, format_command, commands_recorded_at) values (?, ?, 'old', '/tmp/old', '1', '2026-01-01T00:00:00Z', 'host', 'make deps', 'make fmt', '2026-12-03T00:00:00Z')")
        .bind(repo).bind(project).execute(&pool).await.unwrap();
    sqlx::query("insert into repo_recordings (repo_id, field, set_by, user_id, run_id, set_at) values (?, 'environment', 'person', ?, null, '2026-12-03T00:00:00Z'), (?, 'setup', 'upgrade', null, null, '2026-12-03T00:00:01Z'), (?, 'format', 'upgrade', null, null, '2026-12-03T00:00:02Z')")
        .bind(repo).bind(user).bind(repo).bind(repo).execute(&pool).await.unwrap();
    pool.close().await;

    let db = Db::open(&directory).await.unwrap();
    let repos = RepoService::new(&db);
    let mut kept: Vec<(String, String)> = repos
        .recordings(repo)
        .await
        .unwrap()
        .iter()
        .map(|recording| (recording.field.to_string(), recording.set_by.clone()))
        .collect();
    kept.sort();
    assert_eq!(
        kept,
        [
            ("environment".to_string(), "person".to_string()),
            ("format".to_string(), "upgrade".to_string()),
            ("setup".to_string(), "upgrade".to_string()),
        ]
    );
    let stored = repos.get(repo).await.unwrap();
    assert_eq!(stored.cache_variables, "");
    assert!(repos.tool_folders(repo).await.unwrap().is_empty());

    repos
        .set_by_person(
            repo,
            user,
            Edit {
                cache_variables: Some("GOMODCACHE".to_string()),
                ..Edit::default()
            },
        )
        .await
        .unwrap();
    assert!(repos
        .recordings(repo)
        .await
        .unwrap()
        .iter()
        .any(|recording| recording.field == "cache_variables"));
    db.pool.close().await;
    let _ = fs::remove_dir_all(directory);
}
