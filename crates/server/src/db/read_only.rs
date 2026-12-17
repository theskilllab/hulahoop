//! Opening the database only to read it.

use super::Db;
use crate::changes::Changes;
use anyhow::Context;
use hulahoop_core::contract;
use sea_orm::SqlxSqliteConnector;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;
use std::path::Path;
use std::str::FromStr;

impl Db {
    /// The database in `data_dir`, opened read-only: never created, never
    /// migrated, so a command that only reports (such as `doctor`) changes
    /// nothing and can read a database older or newer than itself. `None`
    /// when the data directory has no database yet.
    pub async fn open_read_only(data_dir: &Path) -> anyhow::Result<Option<Db>> {
        let file = contract::database_file(data_dir);
        if !file.exists() {
            return Ok(None);
        }
        let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))?
            .read_only(true);
        let pool = SqlitePool::connect_with(options)
            .await
            .context("opening the SQLite database")?;
        Ok(Some(Db {
            orm: SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone()),
            pool,
            data_dir: data_dir.to_path_buf(),
            changes: Changes::detached(),
        }))
    }
}
