//! Sessions: what a person holds after signing in.
//!
//! A session token is never stored. This service is given its hash and
//! returns hashes; the token is minted and hashed in `auth`.

use crate::db::{now_rfc3339, Db};
use crate::services::members::in_some_workspace;
use anyhow::Result;
use hulahoop_entity::prelude::Sessions;
use hulahoop_entity::sessions::{ActiveModel, Column};
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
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
        Ok(Sessions::find()
            .select_only()
            .column(Column::UserId)
            .filter(Column::TokenHash.eq(token_hash))
            .filter(Column::ExpiresAt.gt(now))
            .filter(in_some_workspace((Sessions, Column::UserId)))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Start a session that ends at `expires_at`, in seconds since the epoch.
    pub async fn create(&self, token_hash: &str, user_id: Uuid, expires_at: i64) -> Result<()> {
        let row = ActiveModel {
            token_hash: Set(token_hash.to_string()),
            user_id: Set(user_id),
            created_at: Set(now_rfc3339()),
            expires_at: Set(expires_at),
        };
        Sessions::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// End one session. A hash that names none changes nothing.
    pub async fn end(&self, token_hash: &str) -> Result<()> {
        Sessions::delete_many()
            .filter(Column::TokenHash.eq(token_hash))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// End every session of a person.
    pub async fn end_all_of(&self, user_id: Uuid) -> Result<()> {
        Sessions::delete_many()
            .filter(Column::UserId.eq(user_id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Drop the sessions that had expired by `now`, and say how many.
    pub async fn purge_expired(&self, now: i64) -> Result<u64> {
        let purged = Sessions::delete_many()
            .filter(Column::ExpiresAt.lte(now))
            .exec(&self.db.orm)
            .await?;
        Ok(purged.rows_affected)
    }
}

#[cfg(test)]
mod tests;
