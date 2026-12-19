//! Handing a queued job to a runner, and the two kinds of job that wait.

use super::{payload_field, RunnerJobService};
use crate::db::now_rfc3339;
use crate::engine::{CLEANUP_AFTER_CANCEL_SECS, CLEANUP_MOVED};
use crate::model::RunnerJob;
use anyhow::Result;
use chrono::{Duration, Utc};
use hulahoop_entity::prelude::{Issues, RunnerJobs, Runs};
use hulahoop_entity::runner_jobs::Column;
use hulahoop_entity::{issues, runs};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

impl RunnerJobService<'_> {
    /// Hand the oldest job that may start to a runner, or `None` when nothing
    /// may. `lumi` picks Lumi's questions or everything else, so a slow job
    /// never holds a question up.
    ///
    /// Two kinds of job wait. Forgetting a mirror waits for every live run of
    /// the repository, whose checkouts are workspaces of it. A cleanup waits
    /// while a run of its task is live or was just cancelled, so a turn never
    /// loses its checkout halfway, and the cleanup of a finished task waits
    /// for the task to be finished.
    pub async fn claim(&self, lumi: bool) -> Result<Option<RunnerJob>> {
        let cutoff = (Utc::now() - Duration::seconds(CLEANUP_AFTER_CANCEL_SECS)).to_rfc3339();
        let kind = if lumi {
            Column::Kind.eq("lumi")
        } else {
            Column::Kind.ne("lumi")
        };
        let candidate = RunnerJobs::find()
            .filter(Column::Status.eq("queued"))
            .filter(kind)
            .filter(waits_to_forget().not())
            .filter(waits_to_clean(&cutoff).not())
            .order_by_asc(Column::CreatedAt)
            .one(&self.db.orm)
            .await?;
        let Some(job) = candidate else {
            return Ok(None);
        };
        // Another runner may have taken it between the read and this write.
        let updated = RunnerJobs::update_many()
            .col_expr(Column::Status, Expr::val("running"))
            .col_expr(Column::ClaimedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(job.id))
            .filter(Column::Status.eq("queued"))
            .exec(&self.db.orm)
            .await?;
        if updated.rows_affected == 0 {
            return Ok(None);
        }
        self.find(job.id).await
    }
}

/// A queued or running run (`runs`).
fn live_run() -> Expr {
    Expr::col((Runs, runs::Column::Status)).is_in(["queued", "running"])
}

/// A job that forgets a mirror while a run of its repository is live.
fn waits_to_forget() -> Expr {
    let live_run_of_repository = Query::select()
        .expr(Expr::val(1))
        .from(Runs)
        .and_where(Expr::col((Runs, runs::Column::RepoId)).equals((RunnerJobs, Column::RepoId)))
        .and_where(live_run())
        .to_owned();
    Expr::col((RunnerJobs, Column::Kind))
        .eq("forget_mirror")
        .and(Expr::exists(live_run_of_repository))
}

/// A cleanup while a run of its task is live or was cancelled after
/// `cutoff`, or, unless its checkout moved, while its task is not finished.
/// `reason` is read null-safe, so a payload without one counts as not moved.
fn waits_to_clean(cutoff: &str) -> Expr {
    let cancelled_lately = Expr::col((Runs, runs::Column::Status))
        .eq("cancelled")
        .and(Expr::col((Runs, runs::Column::FinishedAt)).gt(cutoff));
    let run_of_task = Query::select()
        .expr(Expr::val(1))
        .from(Runs)
        .and_where(Expr::col((Runs, runs::Column::IssueId)).equals((RunnerJobs, Column::IssueId)))
        .and_where(live_run().or(cancelled_lately))
        .to_owned();
    let task_finished = Query::select()
        .expr(Expr::val(1))
        .from(Issues)
        .and_where(Expr::col((Issues, issues::Column::Id)).equals((RunnerJobs, Column::IssueId)))
        .and_where(Expr::col((Issues, issues::Column::Status)).is_in(["done", "cancelled"]))
        .to_owned();
    let reason = payload_field("$.reason");
    let not_moved = reason.clone().is_null().or(reason.ne(CLEANUP_MOVED));
    Expr::col((RunnerJobs, Column::Kind))
        .eq("cleanup")
        .and(Expr::exists(run_of_task).or(not_moved.and(Expr::exists(task_finished).not())))
}
