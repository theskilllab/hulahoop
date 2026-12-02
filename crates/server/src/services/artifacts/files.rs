//! The files inside one artifact: listing, adding and removing them, on disk
//! and in the index.

use super::{clean_filename, unique_filename, ArtifactService};
use crate::model::ArtifactFile;
use anyhow::{anyhow, Context, Result};
use std::path::PathBuf;
use uuid::Uuid;

impl ArtifactService<'_> {
    pub async fn files(&self, artifact_id: Uuid) -> Result<Vec<ArtifactFile>> {
        Ok(sqlx::query_as::<_, ArtifactFile>(
            "select * from artifact_files where artifact_id = ? order by created_at, id",
        )
        .bind(artifact_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    pub async fn file(&self, id: Uuid) -> Result<ArtifactFile> {
        sqlx::query_as::<_, ArtifactFile>("select * from artifact_files where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("artifact file {id} not found"))
    }

    pub fn file_path(&self, file: &ArtifactFile) -> PathBuf {
        self.dir(file.artifact_id).join(&file.filename)
    }

    /// Attach bytes to an artifact. A name already used inside it gets a number,
    /// so two files never overwrite each other on disk.
    pub async fn add_file(
        &self,
        artifact_id: Uuid,
        filename: String,
        mime: Option<String>,
        bytes: &[u8],
    ) -> Result<ArtifactFile> {
        let artifact = self.get(artifact_id).await?;
        let taken: Vec<String> = self
            .files(artifact_id)
            .await?
            .into_iter()
            .map(|file| file.filename)
            .collect();
        let filename = unique_filename(&clean_filename(&filename), &taken);
        let dir = self.dir(artifact_id);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("creating the artifact directory {}", dir.display()))?;
        std::fs::write(dir.join(&filename), bytes)
            .with_context(|| format!("writing the artifact into {}", dir.display()))?;
        let mime = mime.unwrap_or_else(|| "application/octet-stream".into());
        let file = self
            .insert_file_row(&artifact, Uuid::now_v7(), &filename, &mime, bytes)
            .await?;
        if artifact.filename.is_empty() {
            self.mirror_first_file(artifact_id).await?;
        }
        self.touch(artifact_id).await?;
        Ok(file)
    }

    /// The row's own file columns mirror its first file, which is what a task's
    /// run reads. With no file left they are cleared, so the artifact stops
    /// passing for a file.
    async fn mirror_first_file(&self, artifact_id: Uuid) -> Result<()> {
        let first = self.files(artifact_id).await?.into_iter().next();
        sqlx::query(
            "update artifacts set filename = ?, mime = ?, size = ?, sha256 = ? where id = ?",
        )
        .bind(first.as_ref().map_or("", |file| file.filename.as_str()))
        .bind(
            first
                .as_ref()
                .map_or("application/octet-stream", |file| file.mime.as_str()),
        )
        .bind(first.as_ref().map_or(0, |file| file.size))
        .bind(first.as_ref().map_or("", |file| file.sha256.as_str()))
        .bind(artifact_id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    pub async fn remove_file(&self, file_id: Uuid) -> Result<bool> {
        let file = self.file(file_id).await?;
        sqlx::query("delete from artifact_files where id = ?")
            .bind(file_id)
            .execute(&self.db.pool)
            .await?;
        let _ = std::fs::remove_file(self.file_path(&file));
        self.mirror_first_file(file.artifact_id).await?;
        self.touch(file.artifact_id).await?;
        Ok(true)
    }
}
