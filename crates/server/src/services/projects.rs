//! Projects: a unit of work in a workspace, named by a prefix and a colour.

use crate::db::{now_rfc3339, Db};
use crate::model::Project;
use crate::tenancy::PROJECT_COLORS;
use anyhow::{anyhow, bail, Result};
use hulahoop_entity::prelude::Projects;
use hulahoop_entity::projects::{ActiveModel, Column};
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

mod rows;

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
        let row = Projects::find_by_id(id).one(&self.db.orm).await?;
        row.map(Project::try_from).transpose()
    }

    /// One project by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Project> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("project {id} not found"))
    }

    /// A workspace's projects, oldest first.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<Project>> {
        let rows = Projects::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Project::try_from).collect()
    }

    /// The project in a workspace that uses `prefix`. A prefix names a set of
    /// task keys, so two projects cannot share one.
    pub async fn find_by_prefix(
        &self,
        workspace_id: Uuid,
        prefix: &str,
    ) -> Result<Option<Project>> {
        self.find_where(workspace_id, Column::Prefix.eq(prefix))
            .await
    }

    /// The project in a workspace with exactly this name.
    pub async fn find_by_name(&self, workspace_id: Uuid, name: &str) -> Result<Option<Project>> {
        self.find_where(workspace_id, Column::Name.eq(name)).await
    }

    /// The one project in a workspace that `condition` picks.
    async fn find_where(&self, workspace_id: Uuid, condition: Expr) -> Result<Option<Project>> {
        let row = Projects::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(condition)
            .one(&self.db.orm)
            .await?;
        row.map(Project::try_from).transpose()
    }

    /// The first palette colour no project in the workspace wears, or the
    /// palette's next turn once every colour is taken.
    pub async fn next_color(&self, workspace_id: Uuid) -> Result<&'static str> {
        let used: Vec<String> = Projects::find()
            .select_only()
            .column(Column::Color)
            .filter(Column::WorkspaceId.eq(workspace_id))
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(PROJECT_COLORS
            .iter()
            .find(|color| !used.iter().any(|u| u == *color))
            .copied()
            .unwrap_or(PROJECT_COLORS[used.len() % PROJECT_COLORS.len()]))
    }

    /// Store a project inside a transaction the caller holds, so it is kept
    /// or dropped together with the repositories created with it.
    pub async fn create_in<C: ConnectionTrait>(connection: &C, new: NewProject<'_>) -> Result<()> {
        let row = ActiveModel {
            id: Set(new.id),
            workspace_id: Set(new.workspace_id),
            name: Set(new.name.to_string()),
            prefix: Set(Some(new.prefix.to_string())),
            color: Set(new.color.to_string()),
            created_at: Set(now_rfc3339()),
        };
        Projects::insert(row)
            .exec_without_returning(connection)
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
            self.set(id, Column::Color, color).await?;
        }
        self.get(id).await
    }

    pub async fn rename(&self, id: Uuid, name: &str) -> Result<Project> {
        let name = name.trim();
        if name.len() < 2 {
            bail!("a project needs a name");
        }
        self.set(id, Column::Name, name).await?;
        self.get(id).await
    }

    /// Store a new prefix. The caller has checked it is free and rewrites the
    /// task keys that carried the old one.
    pub async fn set_prefix(&self, id: Uuid, prefix: &str) -> Result<()> {
        self.set(id, Column::Prefix, prefix).await
    }

    /// Store one text column of a project. A missing project is left alone.
    async fn set(&self, id: Uuid, column: Column, value: &str) -> Result<()> {
        Projects::update_many()
            .col_expr(column, Expr::val(value))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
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
