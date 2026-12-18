//! A stored skill row turned into what the service hands out.

use crate::model::Skill;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::skills::Model;

impl TryFrom<Model> for Skill {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Skill {
            created_at: stored_time(&row.created_at, "a skill's created_at")?,
            updated_at: stored_time(&row.updated_at, "a skill's updated_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            name: row.name,
            description: row.description,
            source: row.source,
        })
    }
}
