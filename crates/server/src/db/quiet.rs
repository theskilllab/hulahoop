//! A connection whose writes are not announced.

use super::Db;
use anyhow::Context;
use hulahoop_core::{contract, SQLITE_BUSY_TIMEOUT_MS};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{ConnectOptions, SqliteConnection};
use std::str::FromStr;
use std::time::Duration;

impl Db {
    /// A connection outside the pool, without the change hooks the pool's
    /// connections carry. For bulk housekeeping (moving a run's events out,
    /// shrinking the file): through the pool every deleted row would be
    /// announced, and every open screen would reload for it.
    pub async fn quiet_connection(&self) -> anyhow::Result<SqliteConnection> {
        let file = contract::database_file(&self.data_dir);
        SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))?
            .busy_timeout(Duration::from_millis(SQLITE_BUSY_TIMEOUT_MS as u64))
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .connect()
            .await
            .context("opening a quiet connection to the database")
    }
}
