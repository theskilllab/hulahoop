//! A stored connector row turned into what the service hands out. The
//! sealed secret passes through as it is.

use crate::model::ConnectorRow;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::connectors::Model;

impl TryFrom<Model> for ConnectorRow {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(ConnectorRow {
            created_at: stored_time(&row.created_at, "a connector's created_at")?,
            updated_at: stored_time(&row.updated_at, "a connector's updated_at")?,
            id: row.id,
            provider: row.provider,
            kind: row.kind,
            secret_ciphertext: row.secret_ciphertext,
            label: row.label,
            plan: row.plan,
            login_version: row.login_version,
        })
    }
}
