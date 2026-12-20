//! Routines: every read and write of the `routines` table.

use crate::db::{now_rfc3339, Db};
use crate::routines::routine::Routine;
use anyhow::{anyhow, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use hulahoop_entity::prelude::Routines;
use hulahoop_entity::routines::{ActiveModel, Column, Model};
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

pub mod firings;
mod rows;

/// Every read and write of a routine. It holds the database; what it
/// returns is plain data.
pub struct RoutineService<'a> {
    db: &'a Db,
}

impl<'a> RoutineService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One routine by id, deleted ones included.
    pub async fn find(&self, id: Uuid) -> Result<Option<Routine>> {
        Routines::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(Routine::try_from)
            .transpose()
    }

    /// One routine by id; a missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Routine> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("routine {id} not found"))
    }

    /// The routine with this name in the workspace, any case, not deleted.
    pub async fn named(&self, workspace: Uuid, name: &str) -> Result<Option<Routine>> {
        Routines::find()
            .filter(Column::WorkspaceId.eq(workspace))
            .filter(
                Expr::expr(Func::lower(Expr::col(Column::Name))).eq(Func::lower(Expr::val(name))),
            )
            .filter(Column::DeletedAt.is_null())
            .one(&self.db.orm)
            .await?
            .map(Routine::try_from)
            .transpose()
    }

    /// A workspace's routines that are not deleted, oldest first.
    pub async fn list(&self, workspace: Uuid) -> Result<Vec<Routine>> {
        let rows = Routines::find()
            .filter(Column::WorkspaceId.eq(workspace))
            .filter(Column::DeletedAt.is_null())
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        routines(rows)
    }

    /// How many routines a workspace has that are not deleted.
    pub async fn count(&self, workspace: Uuid) -> Result<i64> {
        let count = Routines::find()
            .filter(Column::WorkspaceId.eq(workspace))
            .filter(Column::DeletedAt.is_null())
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// The routines a Lumi job created, deleted ones included, oldest first.
    pub async fn created_by_job(&self, job: Uuid) -> Result<Vec<Routine>> {
        let rows = Routines::find()
            .filter(Column::CreatedJobId.eq(job))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        routines(rows)
    }

    /// Store a new routine.
    pub async fn insert(&self, routine: &Routine) -> Result<()> {
        let row = ActiveModel {
            id: Set(routine.id),
            workspace_id: Set(routine.workspace_id),
            created_by: Set(routine.created_by),
            created_job_id: Set(routine.created_job_id),
            name: Set(routine.name.clone()),
            prompt: Set(routine.prompt.clone()),
            every: Set(routine.every.clone()),
            at: Set(routine.at.clone()),
            weekday: Set(routine.weekday),
            active: Set(i64::from(routine.active)),
            next_fire_at: Set(routine.next_fire_at.map(stamp)),
            deleted_at: Set(routine.deleted_at.map(|at| at.to_rfc3339())),
            created_at: Set(routine.created_at.to_rfc3339()),
            updated_at: Set(routine.updated_at.to_rfc3339()),
        };
        Routines::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Write back what can change on a routine.
    pub async fn save(&self, routine: &Routine) -> Result<()> {
        Routines::update_many()
            .col_expr(Column::Name, Expr::val(routine.name.as_str()))
            .col_expr(Column::Prompt, Expr::val(routine.prompt.as_str()))
            .col_expr(Column::Every, Expr::val(routine.every.as_str()))
            .col_expr(Column::At, Expr::val(routine.at.as_str()))
            .col_expr(Column::Weekday, Expr::val(routine.weekday))
            .col_expr(Column::Active, Expr::val(i64::from(routine.active)))
            .col_expr(
                Column::NextFireAt,
                Expr::val(routine.next_fire_at.map(stamp)),
            )
            .col_expr(
                Column::DeletedAt,
                Expr::val(routine.deleted_at.map(|at| at.to_rfc3339())),
            )
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(routine.id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// A workspace's active routines that are not deleted.
    pub async fn active_in(&self, workspace: Uuid) -> Result<Vec<Routine>> {
        let rows = Routines::find()
            .filter(Column::WorkspaceId.eq(workspace))
            .filter(Column::Active.eq(1))
            .filter(Column::DeletedAt.is_null())
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        routines(rows)
    }

    /// Set when a routine next runs.
    pub async fn set_next(&self, id: Uuid, next: Option<DateTime<Utc>>) -> Result<()> {
        Routines::update_many()
            .col_expr(Column::NextFireAt, Expr::val(next.map(stamp)))
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The active routines whose next run is at or before `now`, soonest first.
    pub async fn due(&self, now: DateTime<Utc>) -> Result<Vec<Routine>> {
        let rows = Routines::find()
            .filter(Column::NextFireAt.lte(stamp(now)))
            .filter(Column::Active.eq(1))
            .filter(Column::DeletedAt.is_null())
            .order_by_asc(Column::NextFireAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        routines(rows)
    }

    /// Move a due routine's next run from `expected` to `next`; false when
    /// another tick moved it first or the routine stopped.
    pub async fn claim_due(
        &self,
        id: Uuid,
        expected: DateTime<Utc>,
        next: DateTime<Utc>,
    ) -> Result<bool> {
        let updated = Routines::update_many()
            .col_expr(Column::NextFireAt, Expr::val(stamp(next)))
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::NextFireAt.eq(stamp(expected)))
            .filter(Column::Active.eq(1))
            .filter(Column::DeletedAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(updated.rows_affected == 1)
    }
}

fn routines(rows: Vec<Model>) -> Result<Vec<Routine>> {
    rows.into_iter().map(Routine::try_from).collect()
}

/// `next_fire_at` as the column holds it: whole seconds, UTC, `Z`. The firing
/// clock compares it as text against a `now` stamped the same way.
pub(super) fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests;
