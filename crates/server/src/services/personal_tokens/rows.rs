//! A stored personal token row turned into what the service hands out.

use super::PersonalToken;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::personal_tokens::Model;

impl TryFrom<Model> for PersonalToken {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(PersonalToken {
            validated_at: stored_time(&row.validated_at, "a personal token's validated_at")?,
            secret_ciphertext: row.secret_ciphertext,
            login: row.login,
            name: row.name,
            avatar_url: row.avatar_url,
            token_hint: row.token_hint,
            problems: row.problems,
        })
    }
}
