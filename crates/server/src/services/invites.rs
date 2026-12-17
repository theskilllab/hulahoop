//! Invites: single-use links that let a person sign up with a role.
//!
//! An invite's token is never stored. This service is given its hash; the
//! token is minted and hashed in `auth`.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use hulahoop_entity::invites::{ActiveModel, Column};
use hulahoop_entity::prelude::Invites;
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryTrait};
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
        let row = ActiveModel {
            token_hash: Set(token_hash.to_string()),
            role: Set(role.to_string()),
            created_by: Set(Some(created_by)),
            created_at: Set(now_rfc3339()),
            expires_at: Set(expires_at),
            used_at: Set(None),
        };
        Invites::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Use an invite inside the transaction that signs a person up, and
    /// return the role it grants. `None` when it is unknown, used or expired
    /// at `now`. Marking it used is the same statement that reads it, so two
    /// sign-ups cannot share one invite.
    pub async fn spend_in<C: ConnectionTrait>(
        connection: &C,
        token_hash: &str,
        now: i64,
    ) -> Result<Option<String>> {
        // Built rather than executed by SeaORM: this build has no `RETURNING`
        // support, and reading the role in a second statement would let two
        // sign-ups spend one invite.
        let spend = Invites::update_many()
            .col_expr(Column::UsedAt, Expr::val(now_rfc3339()))
            .filter(Column::TokenHash.eq(token_hash))
            .filter(Column::UsedAt.is_null())
            .filter(Column::ExpiresAt.gt(now))
            .into_query()
            .returning_col(Column::Role)
            .to_owned();
        let row = connection.query_one(&spend).await?;
        Ok(row
            .map(|row| row.try_get_by_index::<String>(0))
            .transpose()?)
    }
}

#[cfg(test)]
mod tests;
