//! Projects: a unit of work in a workspace, named by a prefix and a colour.

use crate::db::{now_rfc3339, Db};
use crate::model::Project;
use crate::tenancy::PROJECT_COLORS;
use anyhow::{anyhow, bail, Result};
use sqlx::SqliteConnection;
use uuid::Uuid;

/// A project to create. The caller has already settled its prefix and colour.
pub struct NewProject<'a> {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: &'a str,
    pub prefix: &'a str,
    pub color: &'a str,
}

/// Every read and write of a project. It holds the database; what it returns
/// is plain data.
pub struct ProjectService<'a> {
    db: &'a Db,
}

impl<'a> ProjectService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One project by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<Project>> {
        Ok(
            sqlx::query_as::<_, Project>("select * from projects where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// One project by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Project> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("project {id} not found"))
    }

    /// A workspace's projects, oldest first.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<Project>> {
        Ok(sqlx::query_as::<_, Project>(
            "select * from projects where workspace_id = ? order by created_at, id",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The project in a workspace that uses `prefix`. A prefix names a set of
    /// task keys, so two projects cannot share one.
    pub async fn find_by_prefix(
        &self,
        workspace_id: Uuid,
        prefix: &str,
    ) -> Result<Option<Project>> {
        Ok(sqlx::query_as::<_, Project>(
            "select * from projects where workspace_id = ? and prefix = ?",
        )
        .bind(workspace_id)
        .bind(prefix)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The project in a workspace with exactly this name.
    pub async fn find_by_name(&self, workspace_id: Uuid, name: &str) -> Result<Option<Project>> {
        Ok(sqlx::query_as::<_, Project>(
            "select * from projects where workspace_id = ? and name = ?",
        )
        .bind(workspace_id)
        .bind(name)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The first palette colour no project in the workspace wears, or the
    /// palette's next turn once every colour is taken.
    pub async fn next_color(&self, workspace_id: Uuid) -> Result<&'static str> {
        let used: Vec<String> =
            sqlx::query_scalar("select color from projects where workspace_id = ?")
                .bind(workspace_id)
                .fetch_all(&self.db.pool)
                .await?;
        Ok(PROJECT_COLORS
            .iter()
            .find(|color| !used.iter().any(|u| u == *color))
            .copied()
            .unwrap_or(PROJECT_COLORS[used.len() % PROJECT_COLORS.len()]))
    }

    /// Store a project inside a transaction the caller holds, so it is kept
    /// or dropped together with the repositories created with it.
    pub async fn create_in(connection: &mut SqliteConnection, new: NewProject<'_>) -> Result<()> {
        sqlx::query(
            "insert into projects (id, workspace_id, name, prefix, color, created_at) values (?, ?, ?, ?, ?, ?)",
        )
        .bind(new.id)
        .bind(new.workspace_id)
        .bind(new.name)
        .bind(new.prefix)
        .bind(new.color)
        .bind(now_rfc3339())
        .execute(connection)
        .await?;
        Ok(())
    }

    /// Change a project's name and/or colour. The prefix has its own path,
    /// because changing it rewrites task keys.
    pub async fn update(
        &self,
        id: Uuid,
        name: Option<&str>,
        color: Option<&str>,
    ) -> Result<Project> {
        if let Some(color) = color {
            check_color(color)?;
        }
        if let Some(name) = name {
            self.rename(id, name).await?;
        }
        if let Some(color) = color {
            sqlx::query("update projects set color = ? where id = ?")
                .bind(color)
                .bind(id)
                .execute(&self.db.pool)
                .await?;
        }
        self.get(id).await
    }

    pub async fn rename(&self, id: Uuid, name: &str) -> Result<Project> {
        let name = name.trim();
        if name.len() < 2 {
            bail!("a project needs a name");
        }
        sqlx::query("update projects set name = ? where id = ?")
            .bind(name)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        self.get(id).await
    }

    /// Store a new prefix. The caller has checked it is free and rewrites the
    /// task keys that carried the old one.
    pub async fn set_prefix(&self, id: Uuid, prefix: &str) -> Result<()> {
        sqlx::query("update projects set prefix = ? where id = ?")
            .bind(prefix)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}

/// A project wears one of the palette's colours and no other.
pub fn check_color(color: &str) -> Result<()> {
    if !PROJECT_COLORS.contains(&color) {
        bail!("a project colour is one of the eight project colours");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
