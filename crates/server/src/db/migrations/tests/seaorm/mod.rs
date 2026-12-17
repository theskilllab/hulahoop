//! SeaORM migrations run after the SQL ones, through the same safeguards:
//! one connection with foreign keys off, the foreign-key check afterwards,
//! and a failed migration leaving the database as it was.
//!
//! These tests are about migrating, so they run the migrator by hand, each
//! with a migrator of test migrations (`migrations.rs`).

use crate::db::migrate_with;
use hulahoop_migration::sea_orm_migration::MigratorTrait;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{ConnectOptions, SqliteConnection};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

mod check;
mod failure;
mod migrations;
mod rebuild;

/// A folder for one test, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        let path = env::temp_dir().join(format!("hulahoop-seaorm-test-{}", Uuid::now_v7()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn options(file: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .unwrap()
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
}

async fn connect(file: &Path) -> SqliteConnection {
    options(file).connect().await.unwrap()
}

/// Every table, index and trigger as it was created, in a stable order.
async fn objects(file: &Path) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as("select type, name, sql from sqlite_schema order by type, name")
        .fetch_all(&mut connect(file).await)
        .await
        .unwrap()
}

/// The SeaORM migrations recorded as applied, oldest first.
async fn applied(file: &Path) -> Vec<String> {
    sqlx::query_scalar("select version from seaql_migrations order by version")
        .fetch_all(&mut connect(file).await)
        .await
        .unwrap()
}

/// Runs the SQL migrations and then `M`'s, as the server does.
async fn migrated_with<M: MigratorTrait>(file: &Path) -> anyhow::Result<()> {
    migrate_with::<M>(&options(file)).await
}
