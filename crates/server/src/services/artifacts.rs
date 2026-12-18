//! Artifacts: what a task or a milestone keeps. A plan, a spec, a report,
//! notes, or uploaded files, each with an index row and its bytes on disk.

use crate::db::{now_rfc3339, sha256_hex, Db};
use crate::model::{Artifact, ArtifactFile, Issue};
use crate::services::{IssueService, MilestoneService};
use anyhow::{anyhow, Context, Result};
use hulahoop_entity::artifact_files;
use hulahoop_entity::artifacts::{ActiveModel, Column};
use hulahoop_entity::prelude::{ArtifactFiles, Artifacts};
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder, QueryTrait, Select};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

pub use task_files::TaskFile;

/// Every read and write of an artifact, in the database and on disk. It
/// holds the database; what it returns is plain data.
pub struct ArtifactService<'a> {
    db: &'a Db,
}

impl<'a> ArtifactService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn dir(&self, id: Uuid) -> PathBuf {
        self.db.data_dir.join("artifacts").join(id.to_string())
    }

    /// One artifact by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<Artifact>> {
        let row = Artifacts::find_by_id(id).one(&self.db.orm).await?;
        row.map(Artifact::try_from).transpose()
    }

    /// One artifact by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Artifact> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("artifact {id} not found"))
    }

    /// What a project keeps for all its tasks: the artifacts filed under it
    /// and under no task, oldest first.
    pub async fn of_project(&self, project_id: Uuid) -> Result<Vec<Artifact>> {
        self.oldest_first(
            Condition::all()
                .add(Column::ProjectId.eq(project_id))
                .add(Column::IssueId.is_null()),
        )
        .await
    }

    /// What a milestone keeps, oldest first: the artifacts the app shows on
    /// the milestone.
    pub async fn of_milestone(&self, milestone_id: Uuid) -> Result<Vec<Artifact>> {
        self.oldest_first(Condition::all().add(Column::MilestoneId.eq(milestone_id)))
            .await
    }

    /// What is attached to the project itself, oldest first: neither a
    /// task's nor a milestone's.
    pub async fn of_project_only(&self, project_id: Uuid) -> Result<Vec<Artifact>> {
        self.oldest_first(
            Condition::all()
                .add(Column::ProjectId.eq(project_id))
                .add(Column::IssueId.is_null())
                .add(Column::MilestoneId.is_null()),
        )
        .await
    }

    /// Everything a task keeps, documents and files alike, oldest first.
    pub async fn of_issue(&self, issue_id: Uuid) -> Result<Vec<Artifact>> {
        self.oldest_first(Condition::all().add(Column::IssueId.eq(issue_id)))
            .await
    }

    /// The artifacts that meet `condition`, oldest first.
    async fn oldest_first(&self, condition: Condition) -> Result<Vec<Artifact>> {
        artifacts(
            Artifacts::find()
                .filter(condition)
                .order_by_asc(Column::CreatedAt)
                .order_by_asc(Column::Id),
            self.db,
        )
        .await
    }

    pub async fn list(
        &self,
        workspace_id: Uuid,
        milestone_id: Option<Uuid>,
    ) -> Result<Vec<Artifact>> {
        artifacts(
            Artifacts::find()
                .filter(Column::WorkspaceId.eq(workspace_id))
                .apply_if(milestone_id, |select, id| {
                    select.filter(Column::MilestoneId.eq(id))
                })
                .order_by_desc(Column::CreatedAt),
            self.db,
        )
        .await
    }

    /// The task's one current plan, if it has one. Should a person have made a
    /// second `plan` document, the most recently written one is the plan.
    pub async fn plan_of_issue(&self, issue_id: Uuid) -> Result<Option<Artifact>> {
        let row = Artifacts::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::ArtifactType.eq("plan"))
            .order_by_desc(Column::UpdatedAt)
            .order_by_asc(Column::Id)
            .one(&self.db.orm)
            .await?;
        row.map(Artifact::try_from).transpose()
    }

    /// Make `content` the task's plan: it replaces the one plan the task has,
    /// or creates it. The author is whoever wrote this version.
    pub async fn store_plan(
        &self,
        issue: &Issue,
        content: String,
        author: String,
        author_is_agent: bool,
    ) -> Result<Artifact> {
        let Some(plan) = self.plan_of_issue(issue.id).await? else {
            return self
                .create_document(
                    issue.workspace_id,
                    "Plan".into(),
                    "plan".into(),
                    content,
                    Some(issue.id),
                    None,
                    author,
                    author_is_agent,
                )
                .await;
        };
        Artifacts::update_many()
            .col_expr(Column::Content, Expr::value(content))
            .col_expr(Column::Author, Expr::value(author))
            .col_expr(
                Column::AuthorIsAgent,
                Expr::value(i64::from(author_is_agent)),
            )
            .col_expr(Column::UpdatedAt, Expr::value(now_rfc3339()))
            .filter(Column::Id.eq(plan.id))
            .exec(&self.db.orm)
            .await?;
        self.get(plan.id).await
    }

    /// Store bytes on disk and a row in the database. The row is the index; the
    /// file is the thing, kept under `artifacts/<id>/<filename>` so a delete is one
    /// directory and two artifacts can share a filename without ever colliding.
    #[allow(clippy::too_many_arguments)]
    pub async fn store(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
        issue_id: Option<Uuid>,
        title: String,
        filename: String,
        mime: Option<String>,
        bytes: &[u8],
    ) -> Result<Artifact> {
        // A file can only be attached to a task of the same workspace; anything
        // else would leak the file into somebody else's run input.
        if let Some(issue_id) = issue_id {
            let issue = IssueService::new(self.db).get(issue_id).await?;
            if issue.workspace_id != workspace_id {
                return Err(anyhow!("task {issue_id} belongs to another workspace"));
            }
        }
        let title = if title.trim().is_empty() {
            filename.clone()
        } else {
            title.trim().to_string()
        };
        let filename = filename.trim().to_string();
        let filename = clean_filename(&filename);
        let id = Uuid::now_v7();
        let dir = self.dir(id);
        fs::create_dir_all(&dir)
            .with_context(|| format!("creating the artifact directory {}", dir.display()))?;
        fs::write(dir.join(&filename), bytes)
            .with_context(|| format!("writing the artifact into {}", dir.display()))?;
        Artifacts::insert(ActiveModel {
            id: Set(id),
            workspace_id: Set(workspace_id),
            project_id: Set(project_id),
            milestone_id: Set(milestone_id),
            issue_id: Set(issue_id),
            title: Set(title),
            artifact_type: Set("file".to_owned()),
            created_at: Set(now_rfc3339()),
            updated_at: Set(now_rfc3339()),
            content: NotSet,
            author: NotSet,
            author_is_agent: NotSet,
        })
        .exec_without_returning(&self.db.orm)
        .await?;
        let artifact = self.get(id).await?;
        let mime = mime.unwrap_or_else(|| "application/octet-stream".into());
        self.insert_file_row(&artifact, id, &filename, &mime, bytes)
            .await?;
        Ok(artifact)
    }

    async fn insert_file_row(
        &self,
        artifact: &Artifact,
        file_id: Uuid,
        filename: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<ArtifactFile> {
        ArtifactFiles::insert(artifact_files::ActiveModel {
            id: Set(file_id),
            artifact_id: Set(artifact.id),
            filename: Set(filename.to_owned()),
            mime: Set(mime.to_owned()),
            size: Set(bytes.len() as i64),
            sha256: Set(sha256_hex(bytes)),
            created_at: Set(now_rfc3339()),
        })
        .exec_without_returning(&self.db.orm)
        .await?;
        self.file(file_id).await
    }

    /// A document artifact: a type, Markdown content and an author, owned by a
    /// task or a milestone. Its project is the owner's. Files are added after.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_document(
        &self,
        workspace_id: Uuid,
        title: String,
        artifact_type: String,
        content: String,
        issue_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
        author: String,
        author_is_agent: bool,
    ) -> Result<Artifact> {
        let title = title.trim().to_string();
        if title.is_empty() {
            return Err(anyhow!("give the artifact a title"));
        }
        check_artifact_type(&artifact_type)?;
        let (issue_id, milestone_id, project_id) =
            self.owner(workspace_id, issue_id, milestone_id).await?;
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        Artifacts::insert(ActiveModel {
            id: Set(id),
            workspace_id: Set(workspace_id),
            project_id: Set(project_id),
            milestone_id: Set(milestone_id),
            issue_id: Set(issue_id),
            title: Set(title),
            artifact_type: Set(artifact_type),
            content: Set(content),
            author: Set(author),
            author_is_agent: Set(i64::from(author_is_agent)),
            created_at: Set(now.clone()),
            updated_at: Set(now),
        })
        .exec_without_returning(&self.db.orm)
        .await?;
        self.get(id).await
    }

    /// Checks that the owner is in the workspace and returns it with its project.
    async fn owner(
        &self,
        workspace_id: Uuid,
        issue_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
    ) -> Result<(Option<Uuid>, Option<Uuid>, Option<Uuid>)> {
        match (issue_id, milestone_id) {
            (Some(id), None) => {
                let issue = IssueService::new(self.db).get(id).await?;
                if issue.workspace_id != workspace_id {
                    return Err(anyhow!("task {id} belongs to another workspace"));
                }
                Ok((Some(id), None, issue.project_id))
            }
            (None, Some(id)) => {
                let milestone = MilestoneService::new(self.db).get(id).await?;
                if milestone.workspace_id != workspace_id {
                    return Err(anyhow!("milestone {id} belongs to another workspace"));
                }
                Ok((None, Some(id), milestone.project_id))
            }
            _ => Err(anyhow!("an artifact belongs to a task or a milestone")),
        }
    }

    /// Edit the title, type or content, and stamp the update time.
    pub async fn update(
        &self,
        id: Uuid,
        title: Option<String>,
        artifact_type: Option<String>,
        content: Option<String>,
    ) -> Result<Artifact> {
        let artifact = self.get(id).await?;
        let title = title
            .map(|t| t.trim().to_string())
            .unwrap_or(artifact.title);
        if title.is_empty() {
            return Err(anyhow!("give the artifact a title"));
        }
        let artifact_type = artifact_type.unwrap_or(artifact.artifact_type);
        check_artifact_type(&artifact_type)?;
        Artifacts::update_many()
            .col_expr(Column::Title, Expr::value(title))
            .col_expr(Column::ArtifactType, Expr::value(artifact_type))
            .col_expr(
                Column::Content,
                Expr::value(content.unwrap_or(artifact.content)),
            )
            .col_expr(Column::UpdatedAt, Expr::value(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        self.get(id).await
    }

    /// Hand the artifact to another task or milestone; the project follows.
    pub async fn move_to(
        &self,
        id: Uuid,
        issue_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
    ) -> Result<Artifact> {
        let artifact = self.get(id).await?;
        let (issue_id, milestone_id, project_id) = self
            .owner(artifact.workspace_id, issue_id, milestone_id)
            .await?;
        Artifacts::update_many()
            .col_expr(Column::IssueId, Expr::value(issue_id))
            .col_expr(Column::MilestoneId, Expr::value(milestone_id))
            .col_expr(Column::ProjectId, Expr::value(project_id))
            .col_expr(Column::UpdatedAt, Expr::value(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        self.get(id).await
    }

    async fn touch(&self, id: Uuid) -> Result<()> {
        Artifacts::update_many()
            .col_expr(Column::UpdatedAt, Expr::value(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let artifact = self.get(id).await?;
        Artifacts::delete_by_id(id).exec(&self.db.orm).await?;
        let dir = self.dir(artifact.id);
        let _ = fs::remove_dir_all(&dir);
        Ok(true)
    }
}

/// The artifacts a query selects, in its order.
async fn artifacts(select: Select<Artifacts>, db: &Db) -> Result<Vec<Artifact>> {
    select
        .all(&db.orm)
        .await?
        .into_iter()
        .map(Artifact::try_from)
        .collect::<Result<Vec<Artifact>>>()
}

const ARTIFACT_TYPES: [&str; 5] = ["plan", "spec", "report", "notes", "file"];

fn check_artifact_type(artifact_type: &str) -> Result<()> {
    if ARTIFACT_TYPES.contains(&artifact_type) {
        return Ok(());
    }
    Err(anyhow!(
        "an artifact type is one of {}, not {artifact_type:?}",
        ARTIFACT_TYPES.join(", ")
    ))
}

/// The last path segment, with no line breaks, or `artifact` when nothing is left.
pub(crate) fn clean_filename(filename: &str) -> String {
    let name = filename
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or("artifact")
        .replace(['\n', '\r'], "");
    if name.is_empty() {
        "artifact".to_string()
    } else {
        name
    }
}

/// `report.pdf` becomes `report (2).pdf` when `report.pdf` is taken.
pub(crate) fn unique_filename(filename: &str, taken: &[String]) -> String {
    if !taken.iter().any(|name| name == filename) {
        return filename.to_string();
    }
    let (stem, extension) = match filename.rfind('.') {
        Some(dot) if dot > 0 => filename.split_at(dot),
        _ => (filename, ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){extension}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| filename.to_string())
}

mod files;
mod rows;
mod task_files;
#[cfg(test)]
mod tests;
