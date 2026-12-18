//! Milestones: a named body of work in a workspace, with an optional date.

use crate::db::{now_rfc3339, Db};
use crate::model::Milestone;
use anyhow::{anyhow, bail, Result};
use hulahoop_entity::milestones::{ActiveModel, Column};
use hulahoop_entity::prelude::Milestones;
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

mod rows;

/// Every read and write of a milestone. It holds the database; what it
/// returns is plain data.
pub struct MilestoneService<'a> {
    db: &'a Db,
}

impl<'a> MilestoneService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One milestone by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<Milestone>> {
        let row = Milestones::find_by_id(id).one(&self.db.orm).await?;
        row.map(Milestone::try_from).transpose()
    }

    /// One milestone by id. A missing one is an error, for callers that were
    /// handed the id and cannot go on without it.
    pub async fn get(&self, id: Uuid) -> Result<Milestone> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("milestone {id} not found"))
    }

    /// A workspace's milestones, oldest first.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<Milestone>> {
        let rows = Milestones::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by_asc(Column::CreatedAt)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Milestone::try_from).collect()
    }

    /// A new, open milestone. The title is what people refer to it by, so a
    /// title too short to tell milestones apart is refused.
    pub async fn create(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        title: String,
        body: String,
        target_date: Option<String>,
    ) -> Result<Milestone> {
        let title = title.trim().to_string();
        if title.len() < 3 {
            bail!("a milestone needs a title, so it can be referred to later");
        }
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        let row = ActiveModel {
            id: Set(id),
            workspace_id: Set(workspace_id),
            project_id: Set(project_id),
            title: Set(title),
            body: Set(body),
            status: Set("open".to_string()),
            target_date: Set(target_date),
            created_at: Set(now.clone()),
            updated_at: Set(now),
        };
        Milestones::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        self.get(id).await
    }

    /// Change a milestone. A field left as `None` keeps its value, so a date
    /// cannot be cleared this way.
    pub async fn update(
        &self,
        id: Uuid,
        title: Option<String>,
        body: Option<String>,
        status: Option<String>,
        target_date: Option<String>,
    ) -> Result<Milestone> {
        let milestone = self.get(id).await?;
        let status = status.unwrap_or(milestone.status);
        if !matches!(status.as_str(), "open" | "closed") {
            bail!("a milestone is open or closed");
        }
        Milestones::update_many()
            .col_expr(Column::Title, Expr::val(title.unwrap_or(milestone.title)))
            .col_expr(Column::Body, Expr::val(body.unwrap_or(milestone.body)))
            .col_expr(Column::Status, Expr::val(status))
            .col_expr(
                Column::TargetDate,
                Expr::val(target_date.or(milestone.target_date)),
            )
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        self.get(id).await
    }
}

#[cfg(test)]
mod tests;
