//! Every secret the server stores, gathered into a redactor, so none of them
//! reaches the decision model inside what it is shown of a run.

use crate::engine::Engine;
use crate::services::{ConnectorService, PersonalTokenService};
use anyhow::Result;
use hulahoop_core::redact::Redactor;
use serde_json::Value;

/// The sealed fields a connector row can carry. JSON ones (a session file,
/// an OAuth entry) are redacted string by string, as the runner does.
const SEALED_FIELDS: [&str; 5] = ["secret", "token", "contents", "oauth", "private_key"];

impl Engine {
    /// A redactor that knows every connector secret and personal token the
    /// server holds.
    pub(crate) async fn stored_secrets(&self) -> Result<Redactor> {
        let vault = self.vault()?;
        let redactor = Redactor::default();
        for row in ConnectorService::new(&self.db).list().await? {
            for field in SEALED_FIELDS {
                if let Some(opened) = Self::open_field(&vault, &row.secret_ciphertext, field) {
                    learn(&redactor, opened);
                }
            }
        }
        for sealed in PersonalTokenService::new(&self.db).all_sealed().await? {
            if let Ok(token) = vault.open_string(&sealed) {
                learn(&redactor, token);
            }
        }
        Ok(redactor)
    }
}

/// Teach `redactor` a secret, and every string inside it when it is JSON.
fn learn(redactor: &Redactor, secret: String) {
    if let Ok(parsed) = serde_json::from_str::<Value>(&secret) {
        redactor.learn(&parsed);
    }
    redactor.learn(&Value::String(secret));
}
