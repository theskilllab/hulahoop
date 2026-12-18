//! The files inside one artifact: listing, adding and removing them, on disk
//! and in the index.

use super::{clean_filename, unique_filename, ArtifactService};
use crate::model::ArtifactFile;
use anyhow::{anyhow, Context, Result};
use hulahoop_entity::artifact_files::Column;
use hulahoop_entity::prelude::ArtifactFiles;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

impl ArtifactService<'_> {
    pub async fn files(&self, artifact_id: Uuid) -> Result<Vec<ArtifactFile>> {
        ArtifactFiles::find()
            .filter(Column::ArtifactId.eq(artifact_id))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(ArtifactFile::try_from)
            .collect()
    }

    pub async fn file(&self, id: Uuid) -> Result<ArtifactFile> {
        self.find_file(id)
            .await?
            .ok_or_else(|| anyhow!("artifact file {id} not found"))
    }

    /// The file, or `None` when there is none with that id.
    pub async fn find_file(&self, id: Uuid) -> Result<Option<ArtifactFile>> {
        let row = ArtifactFiles::find_by_id(id).one(&self.db.orm).await?;
        row.map(ArtifactFile::try_from).transpose()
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
        fs::create_dir_all(&dir)
            .with_context(|| format!("creating the artifact directory {}", dir.display()))?;
        fs::write(dir.join(&filename), bytes)
            .with_context(|| format!("writing the artifact into {}", dir.display()))?;
        let mime = mime.unwrap_or_else(|| "application/octet-stream".into());
        let file = self
            .insert_file_row(&artifact, Uuid::now_v7(), &filename, &mime, bytes)
            .await?;
        self.touch(artifact_id).await?;
        Ok(file)
    }

    pub async fn remove_file(&self, file_id: Uuid) -> Result<bool> {
        let file = self.file(file_id).await?;
        ArtifactFiles::delete_by_id(file_id)
            .exec(&self.db.orm)
            .await?;
        let _ = fs::remove_file(self.file_path(&file));
        self.touch(file.artifact_id).await?;
        Ok(true)
    }
}
