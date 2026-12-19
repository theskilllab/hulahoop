//! What a run started light reads and writes on its way to build room: the
//! light claim, the request, its wait and its grant.

use super::queue::{created_at_of, differs};
use super::{update, QueuedTask, RunService};
use crate::capacity::reason::Wait;
use crate::model::Run;
use anyhow::Result;
use chrono::Utc;
use hulahoop_core::StopKind;
use hulahoop_entity::prelude::Runs;
use hulahoop_entity::runs::Column;
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

/// A run that waits for build room: it is running, asked and was not granted
/// yet. Its columns are named with the `runs` table.
pub(super) fn waits_for_room() -> Expr {
    Column::Status
        .eq("running")
        .and(Column::RoomAskedAt.is_not_null())
        .and(Column::RoomGrantedAt.is_null())
}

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
        update(id)
            .col_expr(Column::RoomAskedAt, Expr::val(Utc::now().to_rfc3339()))
            .filter(Column::Status.eq("running"))
            .filter(Column::AllowanceBytes.is_not_null())
            .filter(Column::RoomAskedAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Grant a run the build room it asked for: `memory_bytes` of memory. Its
    /// wait is over. `false` when it was granted already.
    pub async fn grant_room(&self, id: Uuid, memory_bytes: u64) -> Result<bool> {
        let updated = update(id)
            .col_expr(Column::RoomGrantedAt, Expr::val(Utc::now().to_rfc3339()))
            .col_expr(
                Column::RoomMemoryBytes,
                Expr::val(i64::try_from(memory_bytes).unwrap_or(i64::MAX)),
            )
            .col_expr(Column::WaitReason, Expr::val(None::<String>))
            .col_expr(Column::WaitDetail, Expr::val(None::<String>))
            .filter(Column::RoomGrantedAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// Say why a run waits for build room. The row is written only when the
    /// reason or its breakdown changed.
    pub async fn set_room_wait(&self, id: Uuid, wait: &Wait) -> Result<()> {
        let detail = wait.detail.as_deref();
        update(id)
            .col_expr(Column::WaitReason, Expr::val(wait.reason.as_str()))
            .col_expr(Column::WaitDetail, Expr::val(detail))
            .filter(waits_for_room())
            .filter(
                differs(Column::WaitReason, Some(wait.reason.as_str()))
                    .or(differs(Column::WaitDetail, detail)),
            )
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The runs on a runner that wait for build room, in no particular order.
    pub async fn asking_on_runner(&self, runner_id: &str) -> Result<Vec<Run>> {
        let rows = Runs::find()
            .filter(Column::RunnerId.eq(runner_id))
            .filter(waits_for_room())
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Run::try_from).collect()
    }

    /// The task of every run on a runner that waits for build room, read as
    /// [`RunService::queued_tasks`] reads a queued run's.
    pub async fn asking_tasks(&self, runner_id: &str) -> Result<Vec<QueuedTask>> {
        self.tasks_where(Column::RunnerId.eq(runner_id).and(waits_for_room()))
            .await
    }

    /// How many runs on a runner run light: started light and not given room.
    pub async fn light_running_on(&self, runner_id: &str) -> Result<u32> {
        let count = Runs::find()
            .filter(Column::Status.eq("running"))
            .filter(Column::RunnerId.eq(runner_id))
            .filter(Column::AllowanceBytes.is_not_null())
            .filter(Column::RoomGrantedAt.is_null())
            .count(&self.db.orm)
            .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// How many runs on a runner hold their whole need: started with it, or
    /// given build room.
    pub async fn heavy_running_on(&self, runner_id: &str) -> Result<u32> {
        let count = Runs::find()
            .filter(Column::Status.eq("running"))
            .filter(Column::RunnerId.eq(runner_id))
            .filter(
                Column::AllowanceBytes
                    .is_null()
                    .or(Column::RoomGrantedAt.is_not_null()),
            )
            .count(&self.db.orm)
            .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// How the task's run before `run` stopped: the newest other run of the
    /// same task that finished and was created no later than `run`.
    pub async fn stopped_before(&self, run: &Run) -> Result<Option<StopKind>> {
        let kind: Option<Option<String>> = Runs::find()
            .select_only()
            .column(Column::StopKind)
            .filter(Column::IssueId.eq(run.issue_id))
            .filter(Column::Id.ne(run.id))
            .filter(Column::FinishedAt.is_not_null())
            .filter(Expr::col((Runs, Column::CreatedAt)).lte(Expr::from(created_at_of(run.id))))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(kind.flatten().as_deref().and_then(StopKind::parse))
    }
}
