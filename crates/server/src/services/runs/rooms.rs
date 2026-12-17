//! What a run started light reads and writes on its way to build room: the
//! light claim, the request, its wait and its grant.

use super::queue::tasks_sql;
use super::{QueuedTask, RunService};
use crate::capacity::reason::Wait;
use crate::model::Run;
use anyhow::Result;
use chrono::Utc;
use hulahoop_core::StopKind;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

/// A run that waits for build room, as SQL on `runs` (unqualified or as the
/// only `runs` in the query): it is running, asked and was not granted yet.
pub(super) const WAITS_FOR_ROOM: &str =
    "status = 'running' and room_asked_at is not null and room_granted_at is null";

impl RunService<'_> {
    /// Hand a queued run to a runner light: it reserves `allowance` bytes
    /// until it is given build room. `false` when it was no longer queued.
    pub async fn claim_light(&self, id: Uuid, runner_id: &str, allowance: u64) -> Result<bool> {
        let allowance = i64::try_from(allowance).unwrap_or(i64::MAX);
        self.claim_with(id, runner_id, Some(allowance)).await
    }

    /// Ask for build room, once: only a running run that started light, and
    /// only the first time, so the request keeps its place in the line.
    pub async fn ask_room(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "update runs set room_asked_at = ?
              where id = ? and status = 'running' and allowance_bytes is not null
                and room_asked_at is null",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Grant a run the build room it asked for: `memory_bytes` of memory. Its
    /// wait is over. `false` when it was granted already.
    pub async fn grant_room(&self, id: Uuid, memory_bytes: u64) -> Result<bool> {
        let updated = sqlx::query(
            "update runs set room_granted_at = ?, room_memory_bytes = ?,
                    wait_reason = null, wait_detail = null
              where id = ? and room_granted_at is null",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(i64::try_from(memory_bytes).unwrap_or(i64::MAX))
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// Say why a run waits for build room. The row is written only when the
    /// reason or its breakdown changed.
    pub async fn set_room_wait(&self, id: Uuid, wait: &Wait) -> Result<()> {
        sqlx::query(AssertSqlSafe(format!(
            "update runs set wait_reason = ?, wait_detail = ?
              where id = ? and {WAITS_FOR_ROOM}
                and (wait_reason is not ? or wait_detail is not ?)"
        )))
        .bind(&wait.reason)
        .bind(&wait.detail)
        .bind(id)
        .bind(&wait.reason)
        .bind(&wait.detail)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The runs on a runner that wait for build room, in no particular order.
    pub async fn asking_on_runner(&self, runner_id: &str) -> Result<Vec<Run>> {
        Ok(sqlx::query_as::<_, Run>(AssertSqlSafe(format!(
            "select * from runs where runner_id = ? and {WAITS_FOR_ROOM}"
        )))
        .bind(runner_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The task of every run on a runner that waits for build room, read as
    /// [`RunService::queued_tasks`] reads a queued run's.
    pub async fn asking_tasks(&self, runner_id: &str) -> Result<Vec<QueuedTask>> {
        let condition =
            format!("r.runner_id = ? and r.id in (select id from runs where {WAITS_FOR_ROOM})");
        Ok(
            sqlx::query_as::<_, QueuedTask>(AssertSqlSafe(tasks_sql(&condition)))
                .bind(runner_id)
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// How many runs on a runner run light: started light and not given room.
    pub async fn light_running_on(&self, runner_id: &str) -> Result<u32> {
        let count: i64 = sqlx::query_scalar(
            "select count(*) from runs where status = 'running' and runner_id = ?
                and allowance_bytes is not null and room_granted_at is null",
        )
        .bind(runner_id)
        .fetch_one(&self.db.pool)
        .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// How many runs on a runner hold their whole need: started with it, or
    /// given build room.
    pub async fn heavy_running_on(&self, runner_id: &str) -> Result<u32> {
        let count: i64 = sqlx::query_scalar(
            "select count(*) from runs where status = 'running' and runner_id = ?
                and (allowance_bytes is null or room_granted_at is not null)",
        )
        .bind(runner_id)
        .fetch_one(&self.db.pool)
        .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// How the task's run before `run` stopped: the newest other run of the
    /// same task that finished and was created no later than `run`.
    pub async fn stopped_before(&self, run: &Run) -> Result<Option<StopKind>> {
        let kind: Option<Option<String>> = sqlx::query_scalar(
            "select stop_kind from runs
              where issue_id = ? and id != ? and finished_at is not null
                and created_at <= (select created_at from runs where id = ?)
              order by created_at desc, id desc limit 1",
        )
        .bind(run.issue_id)
        .bind(run.id)
        .bind(run.id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(kind.flatten().as_deref().and_then(StopKind::parse))
    }
}
