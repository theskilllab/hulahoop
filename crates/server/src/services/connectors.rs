//! Connectors: the stored credentials Hulahoop acts with, one row per
//! provider and kind. The secret in a row is sealed; this service stores and
//! returns it as it is and never opens it.

use crate::db::{now_rfc3339, Db};
use crate::model::ConnectorRow;
use anyhow::Result;
use sqlx::SqliteConnection;
use uuid::Uuid;

/// Every read and write of a stored connector. It holds the database; what
/// it returns is plain data.
pub struct ConnectorService<'a> {
    db: &'a Db,
}

impl<'a> ConnectorService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The row for a provider and kind, or `None` when nothing is stored.
    pub async fn find(&self, provider: &str, kind: &str) -> Result<Option<ConnectorRow>> {
        Ok(sqlx::query_as::<_, ConnectorRow>(
            "select * from connectors where provider = ? and kind = ?",
        )
        .bind(provider)
        .bind(kind)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Every stored connector.
    pub async fn list(&self) -> Result<Vec<ConnectorRow>> {
        Ok(
            sqlx::query_as::<_, ConnectorRow>("select * from connectors")
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// Store a row's secret, replacing whatever it held. A replaced secret
    /// gets a new row id, so a run still holding the old login cannot hand a
    /// refreshed copy of it back over the new one.
    pub async fn store(
        &self,
        provider: &str,
        kind: &str,
        payload: &str,
        label: Option<&str>,
    ) -> Result<()> {
        let now = now_rfc3339();
        sqlx::query(
            "insert into connectors (id, provider, kind, secret_ciphertext, label, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?)
             on conflict(provider, kind) do update set
                 id = excluded.id,
                 secret_ciphertext = excluded.secret_ciphertext,
                 label = excluded.label,
                 updated_at = excluded.updated_at",
        )
        .bind(Uuid::now_v7())
        .bind(provider)
        .bind(kind)
        .bind(payload)
        .bind(label)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Replace a row's secret only if it still holds `old`. Returns whether it
    /// did: a sign-in or another hand-back that landed in between is never
    /// overwritten.
    pub async fn replace_secret(&self, id: Uuid, old: &str, new: &str) -> Result<bool> {
        let stored = sqlx::query(
            "update connectors set secret_ciphertext = ?, login_version = login_version + 1
              where id = ? and secret_ciphertext = ?",
        )
        .bind(new)
        .bind(id)
        .bind(old)
        .execute(&self.db.pool)
        .await?
        .rows_affected();
        Ok(stored > 0)
    }

    /// A row's `login_version`, or `None` when no row has that id any more.
    pub async fn login_version(&self, id: Uuid) -> Result<Option<i64>> {
        Ok(
            sqlx::query_scalar("select login_version from connectors where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// Record the plan a person said they are on, inside the transaction
    /// that updates Cost control's copy of it. Returns whether a row was
    /// there to take it.
    pub async fn set_plan_in(
        connection: &mut SqliteConnection,
        provider: &str,
        kind: &str,
        plan: Option<&str>,
    ) -> Result<bool> {
        let updated = sqlx::query("update connectors set plan = ? where provider = ? and kind = ?")
            .bind(plan)
            .bind(provider)
            .bind(kind)
            .execute(connection)
            .await?
            .rows_affected();
        Ok(updated > 0)
    }

    /// The name shown beside a connector, such as a GitHub App's slug.
    pub async fn set_label(&self, provider: &str, kind: &str, label: &str) -> Result<()> {
        sqlx::query("update connectors set label = ? where provider = ? and kind = ?")
            .bind(label)
            .bind(provider)
            .bind(kind)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Forget a stored credential, and its plan with it.
    pub async fn delete(&self, provider: &str, kind: &str) -> Result<()> {
        sqlx::query("delete from connectors where provider = ? and kind = ?")
            .bind(provider)
            .bind(kind)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
