//! A person's own token for an outside service, such as GitHub: what lets
//! Hulahoop review and merge as them.
//!
//! The token is sealed before it reaches this service, which stores and
//! returns it sealed and never opens it.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::personal_tokens::{ActiveModel, Column};
use hulahoop_entity::prelude::PersonalTokens;
use sea_orm::sea_query::OnConflict;
use sea_orm::ActiveValue::Set;
use sea_orm::{EntityTrait, QuerySelect};
use uuid::Uuid;

mod rows;

/// A stored token with what the service said about its owner.
pub struct PersonalToken {
    pub secret_ciphertext: String,
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub token_hint: String,
    pub problems: String,
    pub validated_at: DateTime<Utc>,
}

/// A token to store, already sealed.
pub struct NewPersonalToken<'a> {
    pub secret_ciphertext: &'a str,
    pub login: &'a str,
    pub name: Option<&'a str>,
    pub avatar_url: Option<&'a str>,
    pub token_hint: &'a str,
    /// JSON: what the token cannot do, as sentences.
    pub problems: &'a str,
    pub validated_at: &'a str,
}

/// Every read and write of a personal token. It holds the database.
pub struct PersonalTokenService<'a> {
    db: &'a Db,
}

impl<'a> PersonalTokenService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// A person's token for `provider`, or `None` when they have stored none.
    pub async fn find(&self, user_id: Uuid, provider: &str) -> Result<Option<PersonalToken>> {
        let row = PersonalTokens::find_by_id((user_id, provider.to_string()))
            .one(&self.db.orm)
            .await?;
        row.map(PersonalToken::try_from).transpose()
    }

    /// Store a person's token for `provider`, replacing the one they had.
    pub async fn store(
        &self,
        user_id: Uuid,
        provider: &str,
        token: NewPersonalToken<'_>,
    ) -> Result<()> {
        let row = ActiveModel {
            user_id: Set(user_id),
            provider: Set(provider.to_string()),
            secret_ciphertext: Set(token.secret_ciphertext.to_string()),
            login: Set(token.login.to_string()),
            name: Set(token.name.map(str::to_string)),
            avatar_url: Set(token.avatar_url.map(str::to_string)),
            token_hint: Set(token.token_hint.to_string()),
            problems: Set(token.problems.to_string()),
            validated_at: Set(token.validated_at.to_string()),
        };
        let replace = OnConflict::columns([Column::UserId, Column::Provider])
            .update_columns([
                Column::SecretCiphertext,
                Column::Login,
                Column::Name,
                Column::AvatarUrl,
                Column::TokenHint,
                Column::Problems,
                Column::ValidatedAt,
            ])
            .to_owned();
        PersonalTokens::insert(row)
            .on_conflict(replace)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Forget a person's token. Returns whether there was one.
    pub async fn delete(&self, user_id: Uuid, provider: &str) -> Result<bool> {
        let done = PersonalTokens::delete_by_id((user_id, provider.to_string()))
            .exec(&self.db.orm)
            .await?;
        Ok(done.rows_affected > 0)
    }

    /// Every stored token, sealed, whoever owns it: what must never be shown
    /// to anything outside.
    pub async fn all_sealed(&self) -> Result<Vec<String>> {
        Ok(PersonalTokens::find()
            .select_only()
            .column(Column::SecretCiphertext)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }
}

#[cfg(test)]
mod tests;
