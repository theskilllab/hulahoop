//! Sessions: what a person holds after signing in.
//!
//! A session token is never stored. This service is given its hash and
//! returns hashes; the token is minted and hashed in `auth`.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use uuid::Uuid;

/// Every read and write of a session. It holds the database.
pub struct SessionService<'a> {
    db: &'a Db,
}

impl<'a> SessionService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Whose session `token_hash` is, if it has not expired at `now` (seconds
    /// since the epoch) and its owner is still in some workspace. A person
    /// who is in no workspace has no access, whatever they still hold.
    pub async fn user_of(&self, token_hash: &str, now: i64) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "select s.user_id from sessions s \
             where s.token_hash = ? and s.expires_at > ? \
             and exists (select 1 from workspace_members m where m.user_id = s.user_id)",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Start a session that ends at `expires_at`, in seconds since the epoch.
    pub async fn create(&self, token_hash: &str, user_id: Uuid, expires_at: i64) -> Result<()> {
        sqlx::query(
            "insert into sessions (token_hash, user_id, created_at, expires_at) values (?, ?, ?, ?)",
        )
        .bind(token_hash)
        .bind(user_id)
        .bind(now_rfc3339())
        .bind(expires_at)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// End one session. A hash that names none changes nothing.
    pub async fn end(&self, token_hash: &str) -> Result<()> {
        sqlx::query("delete from sessions where token_hash = ?")
            .bind(token_hash)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// End every session of a person.
    pub async fn end_all_of(&self, user_id: Uuid) -> Result<()> {
        sqlx::query("delete from sessions where user_id = ?")
            .bind(user_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Drop the sessions that had expired by `now`, and say how many.
    pub async fn purge_expired(&self, now: i64) -> Result<u64> {
        let purged = sqlx::query("delete from sessions where expires_at <= ?")
            .bind(now)
            .execute(&self.db.pool)
            .await?;
        Ok(purged.rows_affected())
    }
}

#[cfg(test)]
mod tests;
