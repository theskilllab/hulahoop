//! A person's own token for an outside service, such as GitHub: what lets
//! Hulahoop review and merge as them.
//!
//! The token is sealed before it reaches this service, which stores and
//! returns it sealed and never opens it.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// A stored token with what the service said about its owner.
#[derive(sqlx::FromRow)]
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
        Ok(sqlx::query_as::<_, PersonalToken>(
            "select secret_ciphertext, login, name, avatar_url, token_hint, problems, validated_at
               from personal_tokens where user_id = ? and provider = ?",
        )
        .bind(user_id)
        .bind(provider)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Store a person's token for `provider`, replacing the one they had.
    pub async fn store(
        &self,
        user_id: Uuid,
        provider: &str,
        token: NewPersonalToken<'_>,
    ) -> Result<()> {
        sqlx::query(
            "insert into personal_tokens
               (user_id, provider, secret_ciphertext, login, name, avatar_url, token_hint, problems, validated_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?)
             on conflict (user_id, provider) do update set
               secret_ciphertext = excluded.secret_ciphertext, login = excluded.login,
               name = excluded.name, avatar_url = excluded.avatar_url,
               token_hint = excluded.token_hint, problems = excluded.problems,
               validated_at = excluded.validated_at",
        )
        .bind(user_id)
        .bind(provider)
        .bind(token.secret_ciphertext)
        .bind(token.login)
        .bind(token.name)
        .bind(token.avatar_url)
        .bind(token.token_hint)
        .bind(token.problems)
        .bind(token.validated_at)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Forget a person's token. Returns whether there was one.
    pub async fn delete(&self, user_id: Uuid, provider: &str) -> Result<bool> {
        let done = sqlx::query("delete from personal_tokens where user_id = ? and provider = ?")
            .bind(user_id)
            .bind(provider)
            .execute(&self.db.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Every stored token, sealed, whoever owns it: what must never be shown
    /// to anything outside.
    pub async fn all_sealed(&self) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar("select secret_ciphertext from personal_tokens")
                .fetch_all(&self.db.pool)
                .await?,
        )
    }
}

#[cfg(test)]
mod tests;
