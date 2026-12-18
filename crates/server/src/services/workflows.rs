//! The workflow document a workspace saved. Parsing it, and what a
//! workspace that never saved one reads, is `workflows.rs`'s.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use hulahoop_entity::prelude::Workflows;
use hulahoop_entity::workflows::{ActiveModel, Column};
use sea_orm::sea_query::OnConflict;
use sea_orm::ActiveValue::Set;
use sea_orm::EntityTrait;
use uuid::Uuid;

/// Reads and writes of workflow documents. It holds the database.
pub struct WorkflowService<'a> {
    db: &'a Db,
}

impl<'a> WorkflowService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// A workspace's document and when it was saved, as stored. `None` when
    /// the workspace never saved one.
    pub async fn find(&self, workspace_id: Uuid) -> Result<Option<(String, Option<String>)>> {
        let row = Workflows::find_by_id(workspace_id)
            .one(&self.db.orm)
            .await?;
        Ok(row.map(|row| (row.source, Some(row.updated_at))))
    }

    /// Save a workspace's document, replacing the one it had.
    pub async fn save(&self, workspace_id: Uuid, source: &str) -> Result<()> {
        let row = ActiveModel {
            workspace_id: Set(workspace_id),
            source: Set(source.to_string()),
            updated_at: Set(now_rfc3339()),
        };
        Workflows::insert(row)
            .on_conflict(
                OnConflict::column(Column::WorkspaceId)
                    .update_columns([Column::Source, Column::UpdatedAt])
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
