//! The `issue_links` table itself: the rebuild that renames `split_from` to
//! `part_of`, and the rule that a task has at most one parent.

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

/// The first migration that knows `part_of`.
const SUB_TASKS: i64 = 57;

type Row = (Uuid, Uuid, String, Option<i64>);

async fn rows(db: &Db) -> Vec<Row> {
    sqlx::query_as(
        "select issue_id, linked_id, kind, position from issue_links order by kind, position, issue_id",
    )
    .fetch_all(&db.pool)
    .await
    .unwrap()
}

async fn insert(db: &Db, issue: Uuid, linked: Uuid, kind: &str, at: &str) {
    sqlx::query(
        "insert into issue_links (issue_id, linked_id, kind, created_at) values (?, ?, ?, ?)",
    )
    .bind(issue)
    .bind(linked)
    .bind(kind)
    .bind(at)
    .execute(&db.pool)
    .await
    .unwrap();
}

/// A database migrated up to, not including, `SUB_TASKS`.
async fn before_sub_tasks(dir: &Path) -> Db {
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
                .filter(|migration| migration.version < SUB_TASKS)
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

/// Two parts split off one task and an `after` link survive the rebuild: the
/// parts are `part_of` in the order they were filed, the `after` row has no
/// position.
#[tokio::test]
async fn the_rebuild_renames_split_from_and_keeps_every_row() {
    let dir = env::temp_dir().join(format!("hulahoop-links-rebuild-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let db = before_sub_tasks(&dir).await;
    let workspace = db.seed_local().await.unwrap();
    let origin = task(&db, workspace, 1, "in_progress").await;
    let later = task(&db, workspace, 2, "backlog").await;
    let earlier = task(&db, workspace, 3, "backlog").await;
    insert(
        &db,
        later,
        origin,
        "split_from",
        "2026-12-01T10:05:00+00:00",
    )
    .await;
    insert(
        &db,
        earlier,
        origin,
        "split_from",
        "2026-12-01T10:01:00+00:00",
    )
    .await;
    insert(&db, later, earlier, "after", "2026-12-01T10:06:00+00:00").await;
    db.pool.close().await;

    let db = Db::open(&dir).await.unwrap();
    assert_eq!(
        rows(&db).await,
        vec![
            (later, earlier, "after".to_string(), None),
            (earlier, origin, "part_of".to_string(), Some(0)),
            (later, origin, "part_of".to_string(), Some(1)),
        ]
    );
    db.pool.close().await;
    let _ = fs::remove_dir_all(&dir);
}

/// A second parent is refused by the database, whatever code writes it.
#[tokio::test]
async fn the_database_refuses_a_second_parent() {
    let (db, workspace) = TestDb::new("links").await;
    let child = task(&db, workspace, 1, "backlog").await;
    let first = task(&db, workspace, 2, "backlog").await;
    let second = task(&db, workspace, 3, "backlog").await;
    let place = |parent: Uuid| {
        sqlx::query("insert into issue_links (issue_id, linked_id, kind, position, created_at) values (?, ?, 'part_of', 0, ?)")
            .bind(child)
            .bind(parent)
            .bind(AT)
            .execute(&db.pool)
    };
    place(first).await.expect("a first parent");
    let refused = place(second).await;
    assert!(refused.is_err(), "a second parent was stored");
    let old = sqlx::query("insert into issue_links (issue_id, linked_id, kind, created_at) values (?, ?, 'split_from', ?)")
        .bind(second)
        .bind(first)
        .bind(AT)
        .execute(&db.pool)
        .await;
    assert!(old.is_err(), "`split_from` is no longer a kind");
}
