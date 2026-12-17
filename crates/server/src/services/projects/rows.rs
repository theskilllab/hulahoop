//! A stored project row turned into what the service hands out.

use crate::model::Project;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::projects::Model;

impl TryFrom<Model> for Project {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Project {
            created_at: stored_time(&row.created_at, "a project's created_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            name: row.name,
            prefix: row.prefix,
            color: row.color,
        })
    }
}
