//! A task's files: every `artifact_files` row of every artifact on the task,
//! as one flat list. The task panel, the run input and the run's MCP tools
//! all read it.

use super::ArtifactService;
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use sqlx::AssertSqlSafe;
use std::path::PathBuf;
use uuid::Uuid;

/// One file on a task, with the artifact that holds it.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct TaskFile {
    /// The file's id, which `/artifacts/<id>` serves.
    pub id: Uuid,
    /// The artifact that holds the file.
    pub artifact_id: Uuid,
    /// The holding artifact's title.
    pub title: String,
    /// The file's name on disk, inside its artifact's directory.
    pub filename: String,
    /// The file's media type.
    pub mime: String,
    /// The file's size in bytes.
    pub size: i64,
    /// When the file was added.
    pub created_at: DateTime<Utc>,
    /// The file is all its artifact holds: a plain upload with no text and no
    /// other file. Removing such a file removes the artifact too.
    pub whole: bool,
}

/// The columns of a [`TaskFile`], from `artifact_files f` joined to `artifacts a`.
const TASK_FILE_COLUMNS: &str =
    "f.id, f.artifact_id, a.title, f.filename, f.mime, f.size, f.created_at,
    (a.artifact_type = 'file' and trim(a.content) = ''
     and (select count(*) from artifact_files o where o.artifact_id = a.id) = 1) as whole";

impl ArtifactService<'_> {
    /// The files attached to one task, oldest first, the order they were added.
    pub async fn files_of_issue(&self, issue_id: Uuid) -> Result<Vec<TaskFile>> {
        Ok(sqlx::query_as::<_, TaskFile>(AssertSqlSafe(format!(
            "select {TASK_FILE_COLUMNS} from artifact_files f join artifacts a on a.id = f.artifact_id
              where a.issue_id = ? order by f.created_at, f.id"
        )))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many files are attached to a task.
    pub async fn count_files_of_issue(&self, issue_id: Uuid) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from artifact_files f join artifacts a on a.id = f.artifact_id where a.issue_id = ?",
        )
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// Where a task file's bytes sit on disk.
    pub fn task_file_path(&self, file: &TaskFile) -> PathBuf {
        self.dir(file.artifact_id).join(&file.filename)
    }
}
