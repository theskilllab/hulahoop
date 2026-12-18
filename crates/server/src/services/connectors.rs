//! Connectors: the stored credentials Hulahoop acts with, one row per
//! provider and kind. The secret in a row is sealed; this service stores and
//! returns it as it is and never opens it.

use crate::db::{now_rfc3339, Db};
use crate::model::ConnectorRow;
use anyhow::Result;
use hulahoop_entity::connectors::{ActiveModel, Column};
use hulahoop_entity::prelude::Connectors;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict};
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QuerySelect};
use uuid::Uuid;

mod rows;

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
        let row = Connectors::find()
            .filter(Column::Provider.eq(provider))
            .filter(Column::Kind.eq(kind))
            .one(&self.db.orm)
            .await?;
        row.map(ConnectorRow::try_from).transpose()
    }

    /// Every stored connector.
    pub async fn list(&self) -> Result<Vec<ConnectorRow>> {
        let rows = Connectors::find().all(&self.db.orm).await?;
        rows.into_iter().map(ConnectorRow::try_from).collect()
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
        // `plan` and `login_version` stay unset, so a new row takes the
        // table's defaults and a replaced one keeps its own.
        let row = ActiveModel {
            id: Set(Uuid::now_v7()),
            provider: Set(provider.to_string()),
            kind: Set(kind.to_string()),
            secret_ciphertext: Set(payload.to_string()),
            label: Set(label.map(str::to_string)),
            created_at: Set(now.clone()),
            updated_at: Set(now),
            ..Default::default()
        };
        Connectors::insert(row)
            .on_conflict(
                OnConflict::columns([Column::Provider, Column::Kind])
                    .update_columns([
                        Column::Id,
                        Column::SecretCiphertext,
                        Column::Label,
                        Column::UpdatedAt,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Replace a row's secret only if it still holds `old`. Returns whether it
    /// did: a sign-in or another hand-back that landed in between is never
    /// overwritten.
    pub async fn replace_secret(&self, id: Uuid, old: &str, new: &str) -> Result<bool> {
        let stored = Connectors::update_many()
            .col_expr(Column::SecretCiphertext, Expr::val(new))
            .col_expr(Column::LoginVersion, Expr::col(Column::LoginVersion).add(1))
            .filter(Column::Id.eq(id))
            .filter(Column::SecretCiphertext.eq(old))
            .exec(&self.db.orm)
            .await?
            .rows_affected;
        Ok(stored > 0)
    }

    /// A row's `login_version`, or `None` when no row has that id any more.
    pub async fn login_version(&self, id: Uuid) -> Result<Option<i64>> {
        Ok(Connectors::find()
            .select_only()
            .column(Column::LoginVersion)
            .filter(Column::Id.eq(id))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Record the plan a person said they are on, inside the transaction
    /// that updates Cost control's copy of it. Returns whether a row was
    /// there to take it.
    pub async fn set_plan_in<C: ConnectionTrait>(
        connection: &C,
        provider: &str,
        kind: &str,
        plan: Option<&str>,
    ) -> Result<bool> {
        let updated = Connectors::update_many()
            .col_expr(Column::Plan, Expr::val(plan.map(str::to_string)))
            .filter(Column::Provider.eq(provider))
            .filter(Column::Kind.eq(kind))
            .exec(connection)
            .await?
            .rows_affected;
        Ok(updated > 0)
    }

    /// The name shown beside a connector, such as a GitHub App's slug.
    pub async fn set_label(&self, provider: &str, kind: &str, label: &str) -> Result<()> {
        Connectors::update_many()
            .col_expr(Column::Label, Expr::val(label))
            .filter(Column::Provider.eq(provider))
            .filter(Column::Kind.eq(kind))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Forget a stored credential, and its plan with it.
    pub async fn delete(&self, provider: &str, kind: &str) -> Result<()> {
        Connectors::delete_many()
            .filter(Column::Provider.eq(provider))
            .filter(Column::Kind.eq(kind))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
