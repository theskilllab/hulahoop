//! Which notes match a search's words, through the full-text index.

use super::MemoryService;
use crate::model::Memory;
use anyhow::Result;
use std::collections::HashSet;
use uuid::Uuid;

impl MemoryService<'_> {
    /// The ids of the workspace's notes that match `words` (an `fts_query`).
    /// A listing narrows its rows by them in Rust: an `in` list of ids would
    /// pass SQLite's limit on bound values in a large workspace.
    pub(super) async fn matching_ids(
        &self,
        workspace_id: Uuid,
        words: &str,
    ) -> Result<HashSet<Uuid>> {
        // sqlx: full-text search (memories_fts) has no entity and stays on sqlx.
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "select m.id from memories_fts join memories m on m.rowid = memories_fts.rowid
             where memories_fts match ? and m.workspace_id = ?",
        )
        .bind(words)
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?;
        Ok(ids.into_iter().collect())
    }

    /// `notes` narrowed to those matching `words`, in their order; all of
    /// them when there are no words.
    pub(super) async fn narrowed(
        &self,
        workspace_id: Uuid,
        notes: Vec<Memory>,
        words: Option<&str>,
    ) -> Result<Vec<Memory>> {
        let Some(words) = words else {
            return Ok(notes);
        };
        let ids = self.matching_ids(workspace_id, words).await?;
        Ok(notes
            .into_iter()
            .filter(|note| ids.contains(&note.id))
            .collect())
    }
}
