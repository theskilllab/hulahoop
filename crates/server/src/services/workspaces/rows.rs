//! A stored workspace row turned into what the service hands out.

use crate::model::Workspace;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::workspaces::Model;

impl TryFrom<Model> for Workspace {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Workspace {
            created_at: stored_time(&row.created_at, "a workspace's created_at")?,
            id: row.id,
            name: row.name,
            slug: row.slug,
            default_prefix: row.default_prefix,
            lumi_harness: row.lumi_harness,
            lumi_model: row.lumi_model,
            time_zone: row.time_zone,
        })
    }
}
