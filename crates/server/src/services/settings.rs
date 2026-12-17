//! Server-wide settings: a small table of named values, such as the
//! registration mode, the server token and when the last sync finished.

use crate::db::Db;
use anyhow::Result;
use hulahoop_entity::meta::{ActiveModel, Column};
use hulahoop_entity::prelude::Meta;
use sea_orm::sea_query::OnConflict;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QuerySelect};

/// Every read and write of a setting. It holds the database.
pub struct SettingService<'a> {
    db: &'a Db,
}

impl<'a> SettingService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The value stored under `key`, or `None` when nothing is.
    pub async fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(Meta::find_by_id(key)
            .select_only()
            .column(Column::Value)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Store `value` under `key`, replacing what was there.
    pub async fn set(&self, key: &str, value: &str) -> Result<()> {
        Meta::insert(setting(key, value))
            .on_conflict(
                OnConflict::column(Column::Key)
                    .update_column(Column::Value)
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Store `value` under `key` only if nothing is stored there yet. Two
    /// callers that both do this end up reading the same value.
    pub async fn set_if_absent(&self, key: &str, value: &str) -> Result<()> {
        Meta::insert(setting(key, value))
            .on_conflict_do_nothing()
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Remove the setting only if it still holds `value`, inside the caller's
    /// transaction. Returns whether this call removed it: of two callers, one
    /// wins, which is what makes a stored token single-use.
    pub async fn take_in<C: ConnectionTrait>(
        connection: &C,
        key: &str,
        value: &str,
    ) -> Result<bool> {
        let taken = Meta::delete_many()
            .filter(Column::Key.eq(key))
            .filter(Column::Value.eq(value))
            .exec(connection)
            .await?;
        Ok(taken.rows_affected == 1)
    }
}

fn setting(key: &str, value: &str) -> ActiveModel {
    ActiveModel {
        key: Set(key.to_string()),
        value: Set(value.to_string()),
    }
}

#[cfg(test)]
mod tests;
