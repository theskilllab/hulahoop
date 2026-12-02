//! Tasks. The code and the table call a task an issue.
//!
//! This is the start of the service: reading one task. The rest of what
//! touches the `issues` table is still in the engine and moves here in steps.

use crate::db::Db;
use crate::model::Issue;
use anyhow::{anyhow, Result};
use uuid::Uuid;

/// Reads of a task. It holds the database; what it returns is plain data.
pub struct IssueService<'a> {
    db: &'a Db,
}

impl<'a> IssueService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One task by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<Issue>> {
        Ok(
            sqlx::query_as::<_, Issue>("select * from issues where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// One task by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Issue> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("issue {id} not found"))
    }
}
