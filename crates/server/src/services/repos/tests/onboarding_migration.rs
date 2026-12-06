//! Migration 0055: every repository there was before onboarding existed is
//! taken as onboarded, so its tasks keep running; one added later is not.

use crate::db::Db;
use hulahoop_core::contract;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

/// The migration that adds onboarding.
const ONBOARDING_FROM: i64 = 55;

#[tokio::test]
async fn a_repository_added_before_0055_is_onboarded_since_it_was_added() {
    let directory =
        env::temp_dir().join(format!("hulahoop-onboarding-backfill-{}", Uuid::now_v7()));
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
        .filter(|migration| migration.version < ONBOARDING_FROM)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    before.run(&pool).await.unwrap();
    let (workspace, project, old, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    sqlx::query("insert into workspaces (id, name, slug, created_at) values (?, 'Old', 'old', '2026-01-01T00:00:00Z')")
        .bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?, ?, 'Old', '2026-01-01T00:00:00Z')")
        .bind(project).bind(workspace).execute(&pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?, ?, 'old', '/tmp/old', '1', '2026-02-03T04:05:06Z')")
        .bind(old).bind(project).execute(&pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?, ?, ?, ?, 'OLD-1', 1, 'Old', 'in_progress', '2026-02-03T04:05:06Z', '2026-02-03T04:05:06Z')")
        .bind(issue).bind(workspace).bind(project).bind(old).execute(&pool).await.unwrap();
    pool.close().await;

    let db = Db::open(&directory).await.unwrap();
    let onboarded: Option<String> =
        sqlx::query_scalar("select onboarded_at from repos where id = ?")
            .bind(old)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(onboarded.as_deref(), Some("2026-02-03T04:05:06Z"));
    let onboards: Option<Uuid> =
        sqlx::query_scalar("select onboards_repo_id from issues where id = ?")
            .bind(issue)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(onboards, None, "an existing task onboards nothing");

    let new = Uuid::now_v7();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?, ?, 'new', '/tmp/new', '1', '2026-12-06T00:00:00Z')")
        .bind(new).bind(project).execute(&db.pool).await.unwrap();
    let onboarded: Option<String> =
        sqlx::query_scalar("select onboarded_at from repos where id = ?")
            .bind(new)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(
        onboarded, None,
        "a repository added now waits for its onboarding"
    );
    db.pool.close().await;
    let _ = fs::remove_dir_all(directory);
}
