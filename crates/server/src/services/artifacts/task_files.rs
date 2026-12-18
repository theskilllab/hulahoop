//! A task's files: every `artifact_files` row of every artifact on the task,
//! as one flat list. The task panel, the run input and the run's MCP tools
//! all read it.

use super::ArtifactService;
use crate::services::stored::stored_time;
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{ArtifactFiles, Artifacts};
use hulahoop_entity::{artifact_files, artifacts};
use sea_orm::sea_query::{Alias, Asterisk, Expr, ExprTrait, Func, Query, SimpleExpr};
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait, Select,
};
use std::path::PathBuf;
use uuid::Uuid;

/// One file on a task, with the artifact that holds it.
#[derive(Debug, Clone, serde::Serialize, SimpleObject)]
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

/// A [`TaskFile`] as the query reads it: the time as stored, `whole` as 0 or 1.
type Row = (Uuid, Uuid, String, String, String, i64, String, i64);

impl ArtifactService<'_> {
    /// The files attached to one task, oldest first, the order they were added.
    pub async fn files_of_issue(&self, issue_id: Uuid) -> Result<Vec<TaskFile>> {
        let rows: Vec<Row> = of_issue(issue_id)
            .select_only()
            .column(artifact_files::Column::Id)
            .column(artifact_files::Column::ArtifactId)
            .column(artifacts::Column::Title)
            .column(artifact_files::Column::Filename)
            .column(artifact_files::Column::Mime)
            .column(artifact_files::Column::Size)
            .column(artifact_files::Column::CreatedAt)
            .expr_as(whole(), "whole")
            .order_by_asc(artifact_files::Column::CreatedAt)
            .order_by_asc(artifact_files::Column::Id)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(task_file).collect()
    }

    /// How many files are attached to a task.
    pub async fn count_files_of_issue(&self, issue_id: Uuid) -> Result<i64> {
        let count = of_issue(issue_id).count(&self.db.orm).await?;
        Ok(i64::try_from(count)?)
    }

    /// Where a task file's bytes sit on disk.
    pub fn task_file_path(&self, file: &TaskFile) -> PathBuf {
        self.dir(file.artifact_id).join(&file.filename)
    }
}

/// The files of every artifact on a task.
fn of_issue(issue_id: Uuid) -> Select<ArtifactFiles> {
    ArtifactFiles::find()
        .join(
            JoinType::InnerJoin,
            artifact_files::Relation::Artifacts.def(),
        )
        .filter(artifacts::Column::IssueId.eq(issue_id))
}

/// Whether the file is all its artifact holds: a plain upload with no text
/// and no other file. The sub-select names its table `o` because the outer
/// query reads `artifact_files` too.
fn whole() -> SimpleExpr {
    let other = Alias::new("o");
    let files_of_artifact = Query::select()
        .expr(Expr::col(Asterisk).count())
        .from_as(ArtifactFiles, other.clone())
        .and_where(
            Expr::col((other, artifact_files::Column::ArtifactId))
                .equals((Artifacts, artifacts::Column::Id)),
        )
        .to_owned();
    Expr::col((Artifacts, artifacts::Column::ArtifactType))
        .eq("file")
        .and(
            Func::cust("trim")
                .arg(Expr::col((Artifacts, artifacts::Column::Content)))
                .eq(""),
        )
        .and(SimpleExpr::from(files_of_artifact).eq(1))
}

fn task_file(row: Row) -> Result<TaskFile> {
    let (id, artifact_id, title, filename, mime, size, created_at, whole) = row;
    Ok(TaskFile {
        id,
        artifact_id,
        title,
        filename,
        mime,
        size,
        created_at: stored_time(&created_at, "an artifact file's created_at")?,
        whole: whole != 0,
    })
}
