//! Personal API tokens: what a script or an MCP client signs in with.
//!
//! A token's value is shown once and never stored. This service is given its
//! hash; the token is minted and hashed in `auth`.

use crate::db::{now_rfc3339, Db};
use crate::model::ApiToken;
use anyhow::Result;
use uuid::Uuid;

/// Every read and write of a personal API token. It holds the database.
pub struct ApiTokenService<'a> {
    db: &'a Db,
}

impl<'a> ApiTokenService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Whose token `token_hash` is, if it has not been revoked and its owner
    /// is still in some workspace.
    pub async fn user_of(&self, token_hash: &str) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "select t.user_id from api_tokens t \
             where t.token_hash = ? and t.revoked_at is null \
             and exists (select 1 from workspace_members m where m.user_id = t.user_id)",
        )
        .bind(token_hash)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// A person's live tokens, newest first: their names, never their values.
    pub async fn list(&self, user_id: Uuid) -> Result<Vec<ApiToken>> {
        Ok(sqlx::query_as::<_, ApiToken>(
            "select id, name, created_at from api_tokens where user_id = ? and revoked_at is null order by created_at desc",
        )
        .bind(user_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Store a new token's hash under a name and return the token's id.
    pub async fn create(&self, user_id: Uuid, name: &str, token_hash: &str) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into api_tokens (id, user_id, name, token_hash, created_at) values (?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(user_id)
        .bind(name)
        .bind(token_hash)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// Revoke one of a person's own tokens. Returns whether it did: someone
    /// else's token, or one already revoked, changes nothing.
    pub async fn revoke(&self, id: Uuid, user_id: Uuid) -> Result<bool> {
        let revoked = sqlx::query(
            "update api_tokens set revoked_at = ? where id = ? and user_id = ? and revoked_at is null",
        )
        .bind(now_rfc3339())
        .bind(id)
        .bind(user_id)
        .execute(&self.db.pool)
        .await?;
        Ok(revoked.rows_affected() == 1)
    }

    /// Revoke every live token of a person.
    pub async fn revoke_all_of(&self, user_id: Uuid) -> Result<()> {
        sqlx::query(
            "update api_tokens set revoked_at = ? where user_id = ? and revoked_at is null",
        )
        .bind(now_rfc3339())
        .bind(user_id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
