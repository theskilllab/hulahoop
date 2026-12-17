//! The upgrade that remembers which tasks a person let through: every task
//! that had a run before `issues.let_through_at` existed keeps the freedom
//! the old rule gave it.

use super::*;
use crate::changes::Changes;
use crate::db::migrations;
use hulahoop_core::contract;
use sea_orm::SqlxSqliteConnector;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::borrow::Cow;
use std::str::FromStr;
use std::{env, fs};

/// The first migration that knows `issues.let_through_at`.
const LET_THROUGH: i64 = 84;

const FIRST_RUN: &str = "2026-12-01T11:00:00+00:00";

async fn let_through_at(db: &Db, issue: Uuid) -> Option<String> {
    sqlx::query_scalar("select let_through_at from issues where id = ?")
        .bind(issue)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

async fn run_at(db: &Db, workspace: Uuid, issue: Uuid, at: &str) {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','m',?,?)")
        .bind(agent).bind(workspace).bind(agent.to_string()).bind(at).bind(at)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt','/tmp','succeeded','m',?)")
        .bind(run).bind(issue).bind(agent).bind(at)
        .execute(&db.pool).await.unwrap();
}

/// A task that ran before the upgrade is let through from its first run; one
/// that never ran is not, and neither is a task that runs after it.
#[tokio::test]
async fn tasks_that_ran_before_the_upgrade_are_let_through_from_their_first_run() {
    let dir = env::temp_dir().join(format!("hulahoop-let-through-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let file = contract::database_file(&dir);
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .unwrap()
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let full = migrations();
    let before = Migrator {
        migrations: Cow::Owned(
            full.iter()
                .filter(|migration| migration.version < LET_THROUGH)
                .cloned()
                .collect(),
        ),
        ..full
    };
    before.run(&pool).await.unwrap();
    let db = Db {
        orm: SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone()),
        pool,
        data_dir: dir.clone(),
        changes: Changes::detached(),
    };
    let workspace = db.seed_local().await.unwrap();
    let ran = task(&db, workspace, 1, "in_progress").await;
    let idle = task(&db, workspace, 2, "todo").await;
    run_at(&db, workspace, ran, "2026-12-01T11:30:00+00:00").await;
    run_at(&db, workspace, ran, FIRST_RUN).await;
    db.pool.close().await;

    let db = Db::open(&dir).await.unwrap();
    assert_eq!(let_through_at(&db, ran).await.as_deref(), Some(FIRST_RUN));
    assert_eq!(let_through_at(&db, idle).await, None, "it never ran");
    run_at(&db, workspace, idle, AT).await;
    assert_eq!(
        let_through_at(&db, idle).await,
        None,
        "a run after the upgrade lets nothing through by itself"
    );
    db.pool.close().await;
    let _ = fs::remove_dir_all(&dir);
}
