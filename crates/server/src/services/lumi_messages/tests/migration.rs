//! The migration that closes proposals nobody applied.

use super::*;
use crate::changes::Changes;
use crate::db::migrations;
use hulahoop_core::contract;
use sea_orm::SqlxSqliteConnector;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::borrow::Cow;
use std::path::Path;
use std::str::FromStr;
use std::{env, fs};

/// The first migration after Lumi stopped proposing and started acting.
const PROPOSALS_CLOSED: i64 = 70;

async fn state_of(db: &Db, id: Uuid) -> Option<String> {
    sqlx::query_scalar("select proposal_state from lumi_messages where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

/// A database migrated up to, not including, `version`.
async fn database_before(dir: &Path, version: i64) -> Db {
    let file = contract::database_file(dir);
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
                .filter(|migration| migration.version < version)
                .cloned()
                .collect(),
        ),
        ..full
    };
    before.run(&pool).await.unwrap();
    Db {
        orm: SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone()),
        pool,
        data_dir: dir.to_path_buf(),
        changes: Changes::detached(),
    }
}

/// Lumi acts through the person tools now and nothing applies a proposal, so
/// an open one would wait for ever: it reads as dismissed. Settled ones and
/// messages with no proposal are left alone.
#[tokio::test]
async fn an_open_proposal_reads_as_dismissed_and_nothing_else_changes() {
    let dir = env::temp_dir().join(format!("hulahoop-lumi-proposals-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let db = database_before(&dir, PROPOSALS_CLOSED).await;
    let workspace = db.seed_local().await.unwrap();
    let mut rows = Vec::new();
    for state in [Some("open"), Some("applied"), Some("dismissed"), None] {
        let id = Uuid::now_v7();
        let proposal = state.map(|_| "{\"title\":\"Tidy the shed\",\"items\":[]}");
        sqlx::query(
            "insert into lumi_messages (id, workspace_id, role, body, proposal, proposal_state, created_at)
             values (?, ?, 'lumi', 'I suggest', ?, ?, ?)",
        )
        .bind(id)
        .bind(workspace)
        .bind(proposal)
        .bind(state)
        .bind(Utc::now().to_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
        rows.push((id, state));
    }
    db.pool.close().await;

    let db = Db::open(&dir).await.unwrap();
    let after: Vec<Option<String>> = {
        let mut states = Vec::new();
        for (id, _) in &rows {
            states.push(state_of(&db, *id).await);
        }
        states
    };
    assert_eq!(
        after,
        vec![
            Some("dismissed".to_string()),
            Some("applied".to_string()),
            Some("dismissed".to_string()),
            None,
        ]
    );
    let proposal: Option<String> =
        sqlx::query_scalar("select proposal from lumi_messages where id = ?")
            .bind(rows[0].0)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(proposal.is_some(), "the column and its text stay");
    db.pool.close().await;
    let _ = fs::remove_dir_all(&dir);
}
