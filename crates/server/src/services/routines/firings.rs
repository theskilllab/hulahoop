//! Routine firings: every read and write of the `routine_firings` table.

use super::stamp;
use crate::db::Db;
use crate::routines::routine::RoutineFiring;
use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::RoutineFirings;
use sea_orm::{ConnectionTrait, DbBackend, EntityTrait, Statement};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

/// Every read and write of a routine's firings. It holds the database; what
/// it returns is plain data.
pub struct RoutineFiringService<'a> {
    db: &'a Db,
}

impl<'a> RoutineFiringService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One firing; a missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<RoutineFiring> {
        sqlx::query_as::<_, RoutineFiring>("select * from routine_firings where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("routine firing {id} not found"))
    }

    /// A routine's firings, newest first.
    pub async fn of_routine(&self, routine: Uuid, limit: i64) -> Result<Vec<RoutineFiring>> {
        Ok(sqlx::query_as::<_, RoutineFiring>(
            "select * from routine_firings where routine_id = ?
             order by started_at desc, id desc limit ?",
        )
        .bind(routine)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The routine's running firing, if one is.
    pub async fn running_of(&self, routine: Uuid) -> Result<Option<RoutineFiring>> {
        Ok(sqlx::query_as::<_, RoutineFiring>(
            "select * from routine_firings where routine_id = ? and status = 'running'",
        )
        .bind(routine)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Store a `running` firing; false when another of the routine runs. The
    /// unique index on the running row decides, so two ticks cannot both win.
    pub async fn start(&self, firing: &RoutineFiring) -> Result<bool> {
        self.insert(firing, "on conflict do nothing").await
    }

    /// Store a firing that is already over (`skipped` or `failed`).
    pub async fn record(&self, firing: &RoutineFiring) -> Result<()> {
        self.insert(firing, "").await?;
        Ok(())
    }

    /// End a running firing as `failed` outside any transaction: its job
    /// could not be queued.
    pub async fn fail(&self, id: Uuid, reason: &str, at: DateTime<Utc>) -> Result<()> {
        sqlx::query(
            "update routine_firings set status = 'failed', reason = ?, finished_at = ?
             where id = ? and status = 'running'",
        )
        .bind(reason)
        .bind(stamp(at))
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The running firing `id`, read inside `connection`'s transaction.
    // Raw: the routines service is still on sqlx; typed when it moves.
    pub async fn running_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
    ) -> Result<Option<RoutineFiring>> {
        let statement = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "select * from routine_firings where id = ? and status = 'running'",
            [id.into()],
        );
        RoutineFirings::find()
            .from_raw_sql(statement)
            .one(connection)
            .await?
            .map(RoutineFiring::try_from)
            .transpose()
    }

    /// End a running firing, inside `connection`'s transaction; false when it
    /// was not running.
    // Raw: the routines service is still on sqlx; typed when it moves.
    pub async fn finish_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
        status: &str,
        reason: Option<&str>,
        message: Option<Uuid>,
    ) -> Result<bool> {
        let statement = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "update routine_firings set status = ?, reason = ?, message_id = ?, finished_at = ?
             where id = ? and status = 'running'",
            [
                status.into(),
                reason.map(str::to_string).into(),
                message.into(),
                stamp(Utc::now()).into(),
                id.into(),
            ],
        );
        let updated = connection.execute_raw(statement).await?;
        Ok(updated.rows_affected() == 1)
    }

    /// Running firings started before `before`.
    pub async fn stuck(&self, before: DateTime<Utc>) -> Result<Vec<RoutineFiring>> {
        Ok(sqlx::query_as::<_, RoutineFiring>(
            "select * from routine_firings where status = 'running' and started_at < ?
             order by started_at, id",
        )
        .bind(stamp(before))
        .fetch_all(&self.db.pool)
        .await?)
    }

    async fn insert(&self, firing: &RoutineFiring, on_conflict: &str) -> Result<bool> {
        let sql = format!(
            "insert into routine_firings (id, routine_id, workspace_id, trigger, status, reason,
               job_id, message_id, due_at, started_at, finished_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) {on_conflict}"
        );
        let inserted = sqlx::query(AssertSqlSafe(sql))
            .bind(firing.id)
            .bind(firing.routine_id)
            .bind(firing.workspace_id)
            .bind(&firing.trigger)
            .bind(&firing.status)
            .bind(&firing.reason)
            .bind(firing.job_id)
            .bind(firing.message_id)
            .bind(stamp(firing.due_at))
            .bind(stamp(firing.started_at))
            .bind(firing.finished_at.map(stamp))
            .execute(&self.db.pool)
            .await?;
        Ok(inserted.rows_affected() == 1)
    }
}
