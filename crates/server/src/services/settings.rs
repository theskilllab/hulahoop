//! Server-wide settings: a small table of named values, such as the
//! registration mode, the server token and when the last sync finished.

use crate::db::Db;
use anyhow::Result;
use sqlx::SqliteConnection;

/// Every read and write of a setting. It holds the database.
pub struct SettingService<'a> {
    db: &'a Db,
}

impl<'a> SettingService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The value stored under `key`, or `None` when nothing is.
    pub async fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("select value from meta where key = ?")
            .bind(key)
            .fetch_optional(&self.db.pool)
            .await?)
    }

    /// Store `value` under `key`, replacing what was there.
    pub async fn set(&self, key: &str, value: &str) -> Result<()> {
        sqlx::query("insert into meta (key, value) values (?, ?) on conflict(key) do update set value = excluded.value")
            .bind(key)
            .bind(value)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Store `value` under `key` only if nothing is stored there yet. Two
    /// callers that both do this end up reading the same value.
    pub async fn set_if_absent(&self, key: &str, value: &str) -> Result<()> {
        sqlx::query("insert or ignore into meta (key, value) values (?, ?)")
            .bind(key)
            .bind(value)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Remove the setting only if it still holds `value`, inside the caller's
    /// transaction. Returns whether this call removed it: of two callers, one
    /// wins, which is what makes a stored token single-use.
    pub async fn take_in(
        connection: &mut SqliteConnection,
        key: &str,
        value: &str,
    ) -> Result<bool> {
        let taken = sqlx::query("delete from meta where key = ? and value = ?")
            .bind(key)
            .bind(value)
            .execute(connection)
            .await?;
        Ok(taken.rows_affected() == 1)
    }
}

#[cfg(test)]
mod tests;
