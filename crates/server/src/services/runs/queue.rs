//! What the scheduler reads and writes: the queue of runs, the claim that
//! hands one to a runner and why a run waits. Where a queued run's task
//! stands is `queued_tasks.rs`, what finished runs measured `measured.rs`.
//! Which run goes next and what it is expected to need is decided in
//! `capacity.rs`.

use super::rooms::waits_for_room;
use super::{count_of, update, RunService};
use crate::capacity::reason::Wait;
use crate::model::Run;
use anyhow::{anyhow, Result};
use chrono::Utc;
use hulahoop_entity::prelude::Runs;
use hulahoop_entity::runs::Column;
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query, SelectStatement};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

impl RunService<'_> {
    /// The queued runs, in no particular order.
    pub async fn queued(&self) -> Result<Vec<Run>> {
        let rows = Runs::find()
            .filter(Column::Status.eq("queued"))
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Run::try_from).collect()
    }

    /// The run that has been queued longest, of those not held until later.
    pub async fn oldest_queued(&self) -> Result<Option<Run>> {
        Runs::find()
            .filter(Column::Status.eq("queued"))
            .filter(not_held())
            .order_by_asc(Column::CreatedAt)
            .one(&self.db.orm)
            .await?
            .map(Run::try_from)
            .transpose()
    }

    /// How many runs a runner has going, by the table.
    pub async fn running_on(&self, runner_id: &str) -> Result<i64> {
        let count = Runs::find()
            .filter(Column::Status.eq("running"))
            .filter(Column::RunnerId.eq(runner_id))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// The runs a runner has going.
    pub async fn running_on_runner(&self, runner_id: &str) -> Result<Vec<Run>> {
        let rows = Runs::find()
            .filter(Column::Status.eq("running"))
            .filter(Column::RunnerId.eq(runner_id))
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Run::try_from).collect()
    }

    /// The tasks that have a run going.
    pub async fn tasks_with_a_running_run(&self) -> Result<Vec<Uuid>> {
        Ok(Runs::find()
            .select_only()
            .column(Column::IssueId)
            .filter(Column::Status.eq("running"))
            .into_tuple::<Uuid>()
            .all(&self.db.orm)
            .await?)
    }

    /// How many runs are going and how many wait: `(running, waiting)`. A
    /// run that waits for build room waits, though it is running.
    pub async fn going_and_waiting(&self) -> Result<(i64, i64)> {
        let going = Column::Status.eq("running").and(waits_for_room().not());
        let waiting = Column::Status.eq("queued").or(waits_for_room());
        let counts = Runs::find()
            .select_only()
            .expr(count_of(going))
            .expr(count_of(waiting))
            .into_tuple::<(i64, i64)>()
            .one(&self.db.orm)
            .await?;
        counts.ok_or_else(|| anyhow!("a sum over runs gave no row"))
    }

    /// Hand a queued run to a runner. `false` when it was no longer queued:
    /// of two runners that try at once, one gets it.
    pub async fn claim(&self, id: Uuid, runner_id: &str) -> Result<bool> {
        self.claim_with(id, runner_id, None).await
    }

    /// [`RunService::claim`], reserving `allowance` bytes for a run started
    /// light, none for one started with its whole need.
    pub(super) async fn claim_with(
        &self,
        id: Uuid,
        runner_id: &str,
        allowance: Option<i64>,
    ) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let updated = update(id)
            .col_expr(Column::Status, Expr::val("running"))
            .col_expr(Column::RunnerId, Expr::val(runner_id))
            .col_expr(Column::ClaimedAt, Expr::val(now.as_str()))
            .col_expr(Column::StartedAt, Expr::val(now.as_str()))
            .col_expr(Column::LastHeartbeatAt, Expr::val(now.as_str()))
            .col_expr(Column::WaitReason, Expr::val(None::<String>))
            .col_expr(Column::WaitDetail, Expr::val(None::<String>))
            .col_expr(Column::AllowanceBytes, Expr::val(allowance))
            .filter(Column::Status.eq("queued"))
            .exec(&self.db.orm)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// Say why a queued run waits, with the breakdown its tooltip shows. The
    /// row is written only when either changed, so a runner polling every
    /// second does not rewrite it every second.
    pub async fn set_wait(&self, id: Uuid, wait: &Wait) -> Result<()> {
        let detail = wait.detail.as_deref();
        update(id)
            .col_expr(Column::WaitReason, Expr::val(wait.reason.as_str()))
            .col_expr(Column::WaitDetail, Expr::val(detail))
            .filter(Column::Status.eq("queued"))
            .filter(
                differs(Column::WaitReason, Some(wait.reason.as_str()))
                    .or(differs(Column::WaitDetail, detail)),
            )
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Say why every queued run waits, when one reason holds them all; such
    /// a reason has no breakdown. A run held until later keeps its own
    /// reason.
    pub async fn set_wait_reason_for_all(&self, reason: &str) -> Result<()> {
        Runs::update_many()
            .col_expr(Column::WaitReason, Expr::val(reason))
            .col_expr(Column::WaitDetail, Expr::val(None::<String>))
            .filter(Column::Status.eq("queued"))
            .filter(differs(Column::WaitReason, Some(reason)).or(Column::WaitDetail.is_not_null()))
            .filter(not_held())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The commit a failed attempt at the same turn left: the run just before
    /// this one on the task, when the same agent ran it, it failed or ran out
    /// of time, and it reported what it had changed. A run a person cancelled
    /// is not carried on from.
    pub async fn unfinished_before(&self, run: &Run) -> Result<Option<String>> {
        let newest_before = Query::select()
            .column((Runs, Column::Id))
            .from(Runs)
            .and_where(Expr::col((Runs, Column::IssueId)).eq(run.issue_id))
            .and_where(Expr::col((Runs, Column::Id)).ne(run.id))
            .and_where(Expr::col((Runs, Column::CreatedAt)).lte(Expr::from(created_at_of(run.id))))
            .order_by((Runs, Column::CreatedAt), Order::Desc)
            .limit(1)
            .to_owned();
        Ok(Runs::find()
            .select_only()
            .column(Column::HeadRevision)
            .filter(Column::AgentId.eq(run.agent_id))
            .filter(Column::Status.is_in(["failed", "timed_out"]))
            .filter(Column::HeadRevision.is_not_null())
            .filter(Expr::col((Runs, Column::Id)).eq(Expr::from(newest_before)))
            .into_tuple::<String>()
            .one(&self.db.orm)
            .await?)
    }

    /// When the run before this one on the same task was created, as stored.
    pub async fn previous_created_at(&self, run: &Run) -> Result<Option<String>> {
        let newest: Option<Option<String>> = Runs::find()
            .select_only()
            .expr(Expr::col((Runs, Column::CreatedAt)).max())
            .filter(Column::IssueId.eq(run.issue_id))
            .filter(Column::Id.ne(run.id))
            .filter(Expr::col((Runs, Column::CreatedAt)).lte(Expr::from(created_at_of(run.id))))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(newest.flatten())
    }
}

/// Whether `column` differs from `value`, NULL counting as a value of its
/// own, as SQL's `is not` compares.
pub(super) fn differs(column: Column, value: Option<&str>) -> Expr {
    match value {
        Some(value) => column.is_null().or(column.ne(value)),
        None => column.is_not_null(),
    }
}

/// When the run `id` was created, as a scalar sub-select over `runs`.
pub(super) fn created_at_of(id: Uuid) -> SelectStatement {
    Query::select()
        .column((Runs, Column::CreatedAt))
        .from(Runs)
        .and_where(Expr::col((Runs, Column::Id)).eq(id))
        .to_owned()
}

/// A run not held until later: it has no `not_before`, or that time has come.
fn not_held() -> Expr {
    Column::NotBefore
        .is_null()
        .or(Column::NotBefore.lte(Utc::now().to_rfc3339()))
}
