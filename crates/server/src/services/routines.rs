//! Routines: every read and write of the `routines` table.

use crate::db::{now_rfc3339, Db};
use crate::routines::routine::Routine;
use anyhow::{anyhow, Result};
use chrono::{DateTime, SecondsFormat, Utc};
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
        Ok(
            sqlx::query_as::<_, Routine>("select * from routines where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// One routine by id; a missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Routine> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("routine {id} not found"))
    }

    /// The routine with this name in the workspace, any case, not deleted.
    pub async fn named(&self, workspace: Uuid, name: &str) -> Result<Option<Routine>> {
        Ok(sqlx::query_as::<_, Routine>(
            "select * from routines
             where workspace_id = ? and lower(name) = lower(?) and deleted_at is null",
        )
        .bind(workspace)
        .bind(name)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// A workspace's routines that are not deleted, oldest first.
    pub async fn list(&self, workspace: Uuid) -> Result<Vec<Routine>> {
        Ok(sqlx::query_as::<_, Routine>(
            "select * from routines where workspace_id = ? and deleted_at is null
             order by created_at, id",
        )
        .bind(workspace)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many routines a workspace has that are not deleted.
    pub async fn count(&self, workspace: Uuid) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from routines where workspace_id = ? and deleted_at is null",
        )
        .bind(workspace)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The routines a Lumi job created, deleted ones included, oldest first.
    pub async fn created_by_job(&self, job: Uuid) -> Result<Vec<Routine>> {
        Ok(sqlx::query_as::<_, Routine>(
            "select * from routines where created_job_id = ? order by created_at, id",
        )
        .bind(job)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Store a new routine.
    pub async fn insert(&self, routine: &Routine) -> Result<()> {
        sqlx::query(
            "insert into routines (id, workspace_id, created_by, created_job_id, name, prompt,
               every, at, weekday, active, next_fire_at, deleted_at, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(routine.id)
        .bind(routine.workspace_id)
        .bind(routine.created_by)
        .bind(routine.created_job_id)
        .bind(&routine.name)
        .bind(&routine.prompt)
        .bind(&routine.every)
        .bind(&routine.at)
        .bind(routine.weekday)
        .bind(routine.active)
        .bind(routine.next_fire_at.map(stamp))
        .bind(routine.deleted_at.map(|at| at.to_rfc3339()))
        .bind(routine.created_at.to_rfc3339())
        .bind(routine.updated_at.to_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Write back what can change on a routine.
    pub async fn save(&self, routine: &Routine) -> Result<()> {
        sqlx::query(
            "update routines set name = ?, prompt = ?, every = ?, at = ?, weekday = ?,
               active = ?, next_fire_at = ?, deleted_at = ?, updated_at = ?
             where id = ?",
        )
        .bind(&routine.name)
        .bind(&routine.prompt)
        .bind(&routine.every)
        .bind(&routine.at)
        .bind(routine.weekday)
        .bind(routine.active)
        .bind(routine.next_fire_at.map(stamp))
        .bind(routine.deleted_at.map(|at| at.to_rfc3339()))
        .bind(now_rfc3339())
        .bind(routine.id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// A workspace's active routines that are not deleted.
    pub async fn active_in(&self, workspace: Uuid) -> Result<Vec<Routine>> {
        Ok(sqlx::query_as::<_, Routine>(
            "select * from routines where workspace_id = ? and active = 1 and deleted_at is null
             order by created_at, id",
        )
        .bind(workspace)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Set when a routine next runs.
    pub async fn set_next(&self, id: Uuid, next: Option<DateTime<Utc>>) -> Result<()> {
        sqlx::query("update routines set next_fire_at = ?, updated_at = ? where id = ?")
            .bind(next.map(stamp))
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The active routines whose next run is at or before `now`, soonest first.
    pub async fn due(&self, now: DateTime<Utc>) -> Result<Vec<Routine>> {
        Ok(sqlx::query_as::<_, Routine>(
            "select * from routines
             where next_fire_at <= ? and active = 1 and deleted_at is null
             order by next_fire_at, id",
        )
        .bind(stamp(now))
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Move a due routine's next run from `expected` to `next`; false when
    /// another tick moved it first or the routine stopped.
    pub async fn claim_due(
        &self,
        id: Uuid,
        expected: DateTime<Utc>,
        next: DateTime<Utc>,
    ) -> Result<bool> {
        let updated = sqlx::query(
            "update routines set next_fire_at = ?, updated_at = ?
             where id = ? and next_fire_at = ? and active = 1 and deleted_at is null",
        )
        .bind(stamp(next))
        .bind(now_rfc3339())
        .bind(id)
        .bind(stamp(expected))
        .execute(&self.db.pool)
        .await?;
        Ok(updated.rows_affected() == 1)
    }
}

/// `next_fire_at` as the column holds it: whole seconds, UTC, `Z`. The firing
/// clock compares it as text against a `now` stamped the same way.
pub(super) fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests;
