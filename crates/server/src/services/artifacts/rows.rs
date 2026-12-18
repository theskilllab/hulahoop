//! Stored artifact rows turned into what the service hands out.

use crate::model::{Artifact, ArtifactFile};
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::{artifact_files, artifacts};

impl TryFrom<artifacts::Model> for Artifact {
    type Error = anyhow::Error;

    fn try_from(row: artifacts::Model) -> Result<Self> {
        Ok(Artifact {
            created_at: stored_time(&row.created_at, "an artifact's created_at")?,
            updated_at: stored_time(&row.updated_at, "an artifact's updated_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            project_id: row.project_id,
            milestone_id: row.milestone_id,
            title: row.title,
            issue_id: row.issue_id,
            artifact_type: row.artifact_type,
            content: row.content,
            author: row.author,
            author_is_agent: row.author_is_agent != 0,
        })
    }
}

impl TryFrom<artifact_files::Model> for ArtifactFile {
    type Error = anyhow::Error;

    fn try_from(row: artifact_files::Model) -> Result<Self> {
        Ok(ArtifactFile {
            created_at: stored_time(&row.created_at, "an artifact file's created_at")?,
            id: row.id,
            artifact_id: row.artifact_id,
            filename: row.filename,
            mime: row.mime,
            size: row.size,
            sha256: row.sha256,
        })
    }
}
