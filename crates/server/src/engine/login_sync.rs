//! Carrying a refreshed subscription sign-in between live runs.
//!
//! A harness that refreshes a sign-in gets a new refresh token, and the old
//! one stops working for every other run holding it. Each live run syncs with
//! the server every few seconds: it hands over what its harness wrote and
//! takes what another run stored since, told apart by the row's
//! `login_version` so no poll opens the vault for nothing.

use super::*;
use crate::connectors;
use crate::services::ConnectorService;
use serde::Serialize;
use serde_json::Value;

/// The server's answer to one sync. `version` is `None` when the run's login
/// is no longer the stored one (a new sign-in, a disconnect); `entry` is the
/// stored sign-in when the run's `version` is behind, as a Pi entry.
#[derive(Debug, Default, Serialize)]
pub struct LoginSync {
    pub stored: bool,
    pub version: Option<i64>,
    pub entry: Option<Value>,
}

impl Engine {
    /// One sync for a live run issued `row` of `connector` at `version`.
    /// `entry`, when given, is the sign-in its harness refreshed and is stored
    /// on the rule of [`Engine::store_refreshed_oauth`]. The caller has checked
    /// that the owner is running and was issued this login.
    pub async fn sync_login(
        &self,
        connector: &str,
        row: Uuid,
        version: i64,
        entry: Option<&Value>,
    ) -> Result<LoginSync> {
        let stored = match entry {
            Some(entry) => self.store_refreshed_oauth(connector, row, entry).await?,
            None => false,
        };
        let current = ConnectorService::new(&self.db).login_version(row).await?;
        if current.is_none_or(|current| current == version) {
            return Ok(LoginSync {
                stored,
                version: current,
                entry: None,
            });
        }
        let known = connectors::entry(connector)
            .ok_or_else(|| anyhow!("unknown connector `{connector}`"))?;
        let Some(secrets) = self.secrets(known).await?.filter(|s| s.row == row) else {
            return Ok(LoginSync {
                stored,
                ..LoginSync::default()
            });
        };
        Ok(LoginSync {
            stored,
            version: Some(secrets.version),
            entry: secrets.refreshing_entry(),
        })
    }
}
