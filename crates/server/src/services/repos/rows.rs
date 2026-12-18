//! Stored repository rows, recordings and tool folders turned into what the
//! service hands out.

use super::settings::Recording;
use super::tool_folders::ToolFolder;
use crate::model::Repo;
use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::repos::Model;
use sea_orm::FromQueryResult;
use uuid::Uuid;

impl TryFrom<Model> for Repo {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Repo {
            fetched_at: optional_time(row.fetched_at, "a repository's fetched_at")?,
            created_at: stored_time(&row.created_at, "a repository's created_at")?,
            commands_recorded_at: optional_time(
                row.commands_recorded_at,
                "a repository's commands_recorded_at",
            )?,
            onboarded_at: optional_time(row.onboarded_at, "a repository's onboarded_at")?,
            base_empty: row.base_empty != 0,
            id: row.id,
            project_id: row.project_id,
            name: row.name,
            remote_url: row.remote_url,
            vcs: row.vcs,
            base_revision: row.base_revision,
            base_bookmark: row.base_bookmark,
            contract: row.contract,
            contract_version: row.contract_version,
            description: row.description,
            environment: row.environment,
            setup_command: row.setup_command,
            format_command: row.format_command,
            command_files: row.command_files,
            cache_variables: row.cache_variables,
        })
    }
}

/// A recording with the names of who set it, as the joined select reads it.
#[derive(FromQueryResult)]
pub(super) struct RecordingRow {
    field: String,
    set_by: String,
    person: Option<String>,
    agent: Option<String>,
    issue_key: Option<String>,
    run_id: Option<Uuid>,
    set_at: String,
}

impl TryFrom<RecordingRow> for Recording {
    type Error = anyhow::Error;

    fn try_from(row: RecordingRow) -> Result<Self> {
        Ok(Recording {
            set_at: stored_time(&row.set_at, "a recording's set_at")?,
            field: row.field,
            set_by: row.set_by,
            person: row.person,
            agent: row.agent,
            issue_key: row.issue_key,
            run_id: row.run_id,
        })
    }
}

/// A folder as the joined select reads it, before `on_path` is split.
#[derive(FromQueryResult)]
pub(super) struct ToolFolderRow {
    id: Uuid,
    repo_id: Uuid,
    path: String,
    on_path: String,
    why: String,
    state: String,
    asked_by: Option<String>,
    issue_key: Option<String>,
    asked_by_run: Option<Uuid>,
    asked_in_issue: Option<Uuid>,
    decided_by: Option<Uuid>,
    decider: Option<String>,
    created_at: String,
    decided_at: Option<String>,
}

impl TryFrom<ToolFolderRow> for ToolFolder {
    type Error = anyhow::Error;

    fn try_from(row: ToolFolderRow) -> Result<Self> {
        Ok(ToolFolder {
            created_at: stored_time(&row.created_at, "a tool folder's created_at")?,
            decided_at: optional_time(row.decided_at, "a tool folder's decided_at")?,
            id: row.id,
            repo_id: row.repo_id,
            path: row.path,
            on_path: row.on_path.lines().map(str::to_string).collect(),
            why: row.why,
            state: row.state,
            asked_by: row.asked_by,
            issue_key: row.issue_key,
            asked_by_run: row.asked_by_run,
            asked_in_issue: row.asked_in_issue,
            decided_by: row.decided_by,
            decider: row.decider,
        })
    }
}

fn optional_time(text: Option<String>, what: &str) -> Result<Option<DateTime<Utc>>> {
    text.map(|text| stored_time(&text, what)).transpose()
}
