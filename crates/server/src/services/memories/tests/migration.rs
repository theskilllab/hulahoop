//! The table rebuild that lets a note belong to a repository.

use super::*;
use crate::changes::Changes;
use crate::db::{migrations, Db};
use chrono::Utc;
use hulahoop_core::contract;
use sea_orm::SqlxSqliteConnector;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::borrow::Cow;
use std::str::FromStr;
use std::{env, fs};

/// The first migration that knows repository notes.
const REPOSITORY_NOTES: i64 = 52;

async fn rowids(db: &Db) -> Vec<(Uuid, i64)> {
    sqlx::query_as("select id, rowid from memories order by rowid")
        .fetch_all(&db.pool)
        .await
        .unwrap()
}

/// Note files are named after the rowid and the full-text index points at it,
/// so the rebuild must keep every note's rowid, gaps included.
#[tokio::test]
async fn notes_written_before_the_rebuild_keep_their_rowid_and_stay_searchable() {
    let dir = env::temp_dir().join(format!("hulahoop-notes-rebuild-{}", Uuid::now_v7()));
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
                .filter(|migration| migration.version < REPOSITORY_NOTES)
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
    let now = Utc::now().to_rfc3339();
    let mut ids = Vec::new();
    for title in ["first lighthouse", "second harbour", "third windmill"] {
        let id = Uuid::now_v7();
        sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, created_at, updated_at) values (?,?,'workspace','','fact',?,'kept',?,?)")
            .bind(id).bind(workspace).bind(title).bind(&now).bind(&now)
            .execute(&db.pool).await.unwrap();
        ids.push(id);
    }
    sqlx::query("delete from memories where id = ?")
        .bind(ids[1])
        .execute(&db.pool)
        .await
        .unwrap();
    let old = rowids(&db).await;
    assert_eq!(old.len(), 2);
    assert_eq!(old[1].1 - old[0].1, 2, "a gap the rebuild must keep");
    db.pool.close().await;

    let db = Db::open(&dir).await.unwrap();
    assert_eq!(rowids(&db).await, old);
    let found = MemoryService::new(&db)
        .list(workspace, None, Some("windmill"), false)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, ids[2]);
    sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, created_at, updated_at) values (?,?,'repository',?,'onboarding','how to work','steps',?,?)")
        .bind(Uuid::now_v7()).bind(workspace).bind(Uuid::now_v7().to_string()).bind(&now).bind(&now)
        .execute(&db.pool).await.expect("a repository may have an onboarding note");
    let refused = sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, created_at, updated_at) values (?,?,'project','x','onboarding','how to work','steps',?,?)")
        .bind(Uuid::now_v7()).bind(workspace).bind(&now).bind(&now)
        .execute(&db.pool).await;
    assert!(refused.is_err(), "only a repository has an onboarding note");
    db.pool.close().await;
    let _ = fs::remove_dir_all(&dir);
}
