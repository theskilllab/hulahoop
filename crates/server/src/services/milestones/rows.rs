//! A stored milestone row turned into what the service hands out.

use crate::model::Milestone;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::milestones::Model;

impl TryFrom<Model> for Milestone {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Milestone {
            created_at: stored_time(&row.created_at, "a milestone's created_at")?,
            updated_at: stored_time(&row.updated_at, "a milestone's updated_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            project_id: row.project_id,
            title: row.title,
            body: row.body,
            status: row.status,
            target_date: row.target_date,
        })
    }
}
