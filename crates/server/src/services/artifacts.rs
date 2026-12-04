//! Artifacts: what a task or a milestone keeps. A plan, a spec, a report,
//! notes, or uploaded files, each with an index row and its bytes on disk.

use crate::db::{now_rfc3339, sha256_hex, Db};
use crate::model::{Artifact, ArtifactFile, Issue};
use crate::services::{IssueService, MilestoneService};
use anyhow::{anyhow, Context, Result};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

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
        Ok(
            sqlx::query_as::<_, Artifact>("select * from artifacts where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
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
        Ok(sqlx::query_as::<_, Artifact>(
            "select * from artifacts where project_id = ? and issue_id is null order by created_at, id",
        )
        .bind(project_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Everything a task keeps, documents and files alike, oldest first.
    pub async fn of_issue(&self, issue_id: Uuid) -> Result<Vec<Artifact>> {
        Ok(sqlx::query_as::<_, Artifact>(
            "select * from artifacts where issue_id = ? order by created_at, id",
        )
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many files are attached to a task.
    pub async fn count_files_of_issue(&self, issue_id: Uuid) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from artifacts where issue_id = ? and filename <> ''",
        )
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    pub fn path(&self, artifact: &Artifact) -> PathBuf {
        self.dir(artifact.id).join(&artifact.filename)
    }

    pub async fn list(
        &self,
        workspace_id: Uuid,
        milestone_id: Option<Uuid>,
    ) -> Result<Vec<Artifact>> {
        let rows = match milestone_id {
            Some(id) => {
                sqlx::query_as::<_, Artifact>(
                    "select * from artifacts where workspace_id = ? and milestone_id = ? order by created_at desc",
                )
                .bind(workspace_id)
                .bind(id)
                .fetch_all(&self.db.pool)
                .await?
            }
            None => {
                sqlx::query_as::<_, Artifact>(
                    "select * from artifacts where workspace_id = ? order by created_at desc",
                )
                .bind(workspace_id)
                .fetch_all(&self.db.pool)
                .await?
            }
        };
        Ok(rows)
    }

    /// The files attached to one task, oldest first, the order they were added.
    pub async fn files_of_issue(&self, issue_id: Uuid) -> Result<Vec<Artifact>> {
        Ok(sqlx::query_as::<_, Artifact>(
            "select * from artifacts where issue_id = ? and filename <> '' order by created_at, id",
        )
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The task's one current plan, if it has one. Should a person have made a
    /// second `plan` document, the most recently written one is the plan.
    pub async fn plan_of_issue(&self, issue_id: Uuid) -> Result<Option<Artifact>> {
        Ok(sqlx::query_as::<_, Artifact>(
            "select * from artifacts where issue_id = ? and artifact_type = 'plan'
              order by updated_at desc, id limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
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
        sqlx::query(
            "update artifacts set content = ?, author = ?, author_is_agent = ?, updated_at = ? where id = ?",
        )
        .bind(&content)
        .bind(&author)
        .bind(author_is_agent)
        .bind(now_rfc3339())
        .bind(plan.id)
        .execute(&self.db.pool)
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
        kind: Option<String>,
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
        let kind = kind.unwrap_or_else(|| match filename.rsplit('.').next() {
            Some("png" | "jpg" | "jpeg" | "gif" | "svg" | "webp") => "image".into(),
            Some("zip" | "tar" | "gz" | "tgz") => "archive".into(),
            Some("md" | "txt" | "pdf" | "json" | "yaml" | "yml") => "document".into(),
            _ => "file".into(),
        });
        sqlx::query(
            "insert into artifacts (id, workspace_id, project_id, milestone_id, issue_id, title, kind, filename, mime, size, sha256, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(project_id)
        .bind(milestone_id)
        .bind(issue_id)
        .bind(&title)
        .bind(&kind)
        .bind(&filename)
        .bind(mime.unwrap_or_else(|| "application/octet-stream".into()))
        .bind(bytes.len() as i64)
        .bind(sha256_hex(bytes))
        .bind(now_rfc3339())
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        let artifact = self.get(id).await?;
        self.insert_file_row(&artifact, id, &artifact.filename, &artifact.mime, bytes)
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
        sqlx::query(
            "insert into artifact_files (id, artifact_id, filename, mime, size, sha256, created_at)
             values (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(file_id)
        .bind(artifact.id)
        .bind(filename)
        .bind(mime)
        .bind(bytes.len() as i64)
        .bind(sha256_hex(bytes))
        .bind(now_rfc3339())
        .execute(&self.db.pool)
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
        sqlx::query(
            "insert into artifacts (id, workspace_id, project_id, milestone_id, issue_id, title, kind, filename, mime, size, sha256,
                                    artifact_type, content, author, author_is_agent, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, '', 'application/octet-stream', 0, '', ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(project_id)
        .bind(milestone_id)
        .bind(issue_id)
        .bind(&title)
        .bind(if artifact_type == "file" { "file" } else { "document" })
        .bind(&artifact_type)
        .bind(&content)
        .bind(&author)
        .bind(author_is_agent)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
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
        sqlx::query(
            "update artifacts set title = ?, artifact_type = ?, content = ?, updated_at = ? where id = ?",
        )
        .bind(&title)
        .bind(&artifact_type)
        .bind(content.unwrap_or(artifact.content))
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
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
        sqlx::query(
            "update artifacts set issue_id = ?, milestone_id = ?, project_id = ?, updated_at = ? where id = ?",
        )
        .bind(issue_id)
        .bind(milestone_id)
        .bind(project_id)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        self.get(id).await
    }

    async fn touch(&self, id: Uuid) -> Result<()> {
        sqlx::query("update artifacts set updated_at = ? where id = ?")
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let artifact = self.get(id).await?;
        sqlx::query("delete from artifacts where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        let dir = self.dir(artifact.id);
        let _ = fs::remove_dir_all(&dir);
        Ok(true)
    }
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
#[cfg(test)]
mod tests;
