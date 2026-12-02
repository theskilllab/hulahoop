//! Invites: single-use links that let a person sign up with a role.
//!
//! An invite's token is never stored. This service is given its hash; the
//! token is minted and hashed in `auth`.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use sqlx::SqliteConnection;
use uuid::Uuid;

/// Every read and write of an invite. It holds the database.
pub struct InviteService<'a> {
    db: &'a Db,
}

impl<'a> InviteService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Store an invite that grants `role` and ends at `expires_at`, in seconds
    /// since the epoch.
    pub async fn create(
        &self,
        token_hash: &str,
        role: &str,
        created_by: Uuid,
        expires_at: i64,
    ) -> Result<()> {
        sqlx::query(
            "insert into invites (token_hash, role, created_by, created_at, expires_at) values (?, ?, ?, ?, ?)",
        )
        .bind(token_hash)
        .bind(role)
        .bind(created_by)
        .bind(now_rfc3339())
        .bind(expires_at)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Use an invite inside the transaction that signs a person up, and
    /// return the role it grants. `None` when it is unknown, used or expired
    /// at `now`. Marking it used is the same statement that reads it, so two
    /// sign-ups cannot share one invite.
    pub async fn spend_in(
        connection: &mut SqliteConnection,
        token_hash: &str,
        now: i64,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "update invites set used_at = ? where token_hash = ? and used_at is null and expires_at > ? returning role",
        )
        .bind(now_rfc3339())
        .bind(token_hash)
        .bind(now)
        .fetch_optional(connection)
        .await?)
    }
}

#[cfg(test)]
mod tests;
