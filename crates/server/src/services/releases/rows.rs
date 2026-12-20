//! Stored release and release writing rows turned into what the services
//! hand out.

use crate::services::release_drafts::Release;
use crate::services::release_writings::ReleaseWriting;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::{release_writings, releases};

impl TryFrom<releases::Model> for Release {
    type Error = anyhow::Error;

    fn try_from(row: releases::Model) -> Result<Self> {
        Ok(Release {
            created_at: stored_time(&row.created_at, "releases.created_at")?,
            updated_at: stored_time(&row.updated_at, "releases.updated_at")?,
            publish_started_at: row
                .publish_started_at
                .as_deref()
                .map(|at| stored_time(at, "releases.publish_started_at"))
                .transpose()?,
            published_at: row
                .published_at
                .as_deref()
                .map(|at| stored_time(at, "releases.published_at"))
                .transpose()?,
            prerelease: row.prerelease != 0,
            id: row.id,
            workspace_id: row.workspace_id,
            milestone_id: row.milestone_id,
            repo_id: row.repo_id,
            version: row.version,
            name: row.name,
            target: row.target,
            target_commit: row.target_commit,
            notes: row.notes,
            created_by: row.created_by,
            publish_error: row.publish_error,
            published_by: row.published_by,
            github_release_id: row.github_release_id,
            github_url: row.github_url,
        })
    }
}

impl TryFrom<release_writings::Model> for ReleaseWriting {
    type Error = anyhow::Error;

    fn try_from(row: release_writings::Model) -> Result<Self> {
        Ok(ReleaseWriting {
            started_at: stored_time(&row.started_at, "release_writings.started_at")?,
            finished_at: row
                .finished_at
                .as_deref()
                .map(|at| stored_time(at, "release_writings.finished_at"))
                .transpose()?,
            id: row.id,
            workspace_id: row.workspace_id,
            repo_id: row.repo_id,
            input_key: row.input_key,
            task_count: row.task_count,
            status: row.status,
            notes: row.notes,
            reason: row.reason,
            job_id: row.job_id,
            asked_by: row.asked_by,
        })
    }
}
