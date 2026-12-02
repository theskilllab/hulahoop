//! The workflow document a workspace saved. Parsing it, and what a
//! workspace that never saved one reads, is `workflows.rs`'s.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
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
        Ok(
            sqlx::query_as("select source, updated_at from workflows where workspace_id = ?")
                .bind(workspace_id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// Save a workspace's document, replacing the one it had.
    pub async fn save(&self, workspace_id: Uuid, source: &str) -> Result<()> {
        sqlx::query(
            "insert into workflows (workspace_id, source, updated_at) values (?, ?, ?) \
             on conflict (workspace_id) do update set source = excluded.source, \
             updated_at = excluded.updated_at",
        )
        .bind(workspace_id)
        .bind(source)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
