//! Personal API tokens: what a script or an MCP client signs in with.
//!
//! A token's value is shown once and never stored. This service is given its
//! hash; the token is minted and hashed in `auth`.

use crate::db::{now_rfc3339, Db};
use crate::model::ApiToken;
use crate::services::members::in_some_workspace;
use anyhow::Result;
use hulahoop_entity::api_tokens::{ActiveModel, Column};
use hulahoop_entity::prelude::ApiTokens;
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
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
        Ok(ApiTokens::find()
            .select_only()
            .column(Column::UserId)
            .filter(Column::TokenHash.eq(token_hash))
            .filter(Column::RevokedAt.is_null())
            .filter(in_some_workspace((ApiTokens, Column::UserId)))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// A person's live tokens, newest first: their names, never their values.
    pub async fn list(&self, user_id: Uuid) -> Result<Vec<ApiToken>> {
        let rows: Vec<(Uuid, String, String)> = ApiTokens::find()
            .select_only()
            .columns([Column::Id, Column::Name, Column::CreatedAt])
            .filter(Column::UserId.eq(user_id))
            .filter(Column::RevokedAt.is_null())
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, name, created_at)| ApiToken {
                id,
                name,
                created_at,
            })
            .collect())
    }

    /// Store a new token's hash under a name and return the token's id.
    pub async fn create(&self, user_id: Uuid, name: &str, token_hash: &str) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let row = ActiveModel {
            id: Set(id),
            user_id: Set(user_id),
            name: Set(name.to_string()),
            token_hash: Set(token_hash.to_string()),
            created_at: Set(now_rfc3339()),
            revoked_at: Set(None),
        };
        ApiTokens::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(id)
    }

    /// Revoke one of a person's own tokens. Returns whether it did: someone
    /// else's token, or one already revoked, changes nothing.
    pub async fn revoke(&self, id: Uuid, user_id: Uuid) -> Result<bool> {
        let revoked = ApiTokens::update_many()
            .col_expr(Column::RevokedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::UserId.eq(user_id))
            .filter(Column::RevokedAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(revoked.rows_affected == 1)
    }

    /// Revoke every live token of a person.
    pub async fn revoke_all_of(&self, user_id: Uuid) -> Result<()> {
        ApiTokens::update_many()
            .col_expr(Column::RevokedAt, Expr::val(now_rfc3339()))
            .filter(Column::UserId.eq(user_id))
            .filter(Column::RevokedAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
