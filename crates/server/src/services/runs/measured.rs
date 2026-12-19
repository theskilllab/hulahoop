//! What finished runs measured: what a runner reports of a run's use, and the
//! history the scheduler predicts a run's need from.

use super::{update, RunService};
use crate::services::stored::row_limit;
use anyhow::Result;
use hulahoop_entity::prelude::Runs;
use hulahoop_entity::runs::Column;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

/// What a finished run measured: peak memory in bytes, processor cores,
/// growth on disk in bytes, the peak of its largest process, and the cores it
/// was allowed.
pub type Measured = (i64, f64, i64, Option<i64>, Option<f64>);

/// What a runner measured of a run that finished.
pub struct Resources<'a> {
    pub peak_memory_bytes: Option<i64>,
    pub cpu_cores: Option<f64>,
    pub disk_growth_bytes: Option<i64>,
    pub resource_scope: Option<&'a str>,
    pub peak_process_bytes: Option<i64>,
    pub cores_allowed: Option<f64>,
}

impl RunService<'_> {
    /// Record what a runner measured of a run. A measure it did not send
    /// keeps what was there. Growth below zero (a turn that deleted more than
    /// it built) is stored as none, and only the scope this reader knows is
    /// kept: an unknown word must not pass for a measure fit to predict from.
    pub async fn record_resources(&self, id: Uuid, measured: Resources<'_>) -> Result<()> {
        let cpu_cores = measured
            .cpu_cores
            .filter(|cores| cores.is_finite())
            .map(|cores| f64::max(cores, 0.0));
        let cores_allowed = measured
            .cores_allowed
            .filter(|cores| cores.is_finite() && *cores >= 1.0);
        let mut record = update(id)
            .col_expr(
                Column::ResourceScope,
                Expr::val(measured.resource_scope.filter(|scope| *scope == "tree")),
            )
            .col_expr(
                Column::PeakProcessBytes,
                Expr::val(measured.peak_process_bytes.map(|bytes| Ord::max(bytes, 0))),
            )
            .col_expr(Column::CoresAllowed, Expr::val(cores_allowed));
        if let Some(bytes) = measured.peak_memory_bytes {
            record = record.col_expr(Column::PeakMemoryBytes, Expr::val(Ord::max(bytes, 0)));
        }
        if let Some(cores) = cpu_cores {
            record = record.col_expr(Column::CpuCores, Expr::val(cores));
        }
        if let Some(bytes) = measured.disk_growth_bytes {
            record = record.col_expr(Column::DiskGrowthBytes, Expr::val(Ord::max(bytes, 0)));
        }
        record.exec(&self.db.orm).await?;
        Ok(())
    }

    /// What the newest `limit` fully measured runs used, in a repository (or
    /// with `None`, in none), by `agent` when one is named. `later_turns_only`
    /// keeps the runs that were not their task's first, whose checkout
    /// already existed; `given_room_only` the runs given build room.
    pub async fn measured_history(
        &self,
        repo_id: Option<Uuid>,
        agent_id: Option<Uuid>,
        later_turns_only: bool,
        given_room_only: bool,
        limit: i64,
    ) -> Result<Vec<Measured>> {
        let mut query = Runs::find()
            .select_only()
            .column(Column::PeakMemoryBytes)
            .column(Column::CpuCores)
            .column(Column::DiskGrowthBytes)
            .column(Column::PeakProcessBytes)
            .column(Column::CoresAllowed)
            .filter(Column::PeakMemoryBytes.is_not_null())
            .filter(Column::CpuCores.is_not_null())
            .filter(Column::DiskGrowthBytes.is_not_null())
            .filter(Column::FinishedAt.is_not_null())
            .filter(Column::ResourceScope.eq("tree"));
        query = match repo_id {
            Some(repo) => query.filter(Column::RepoId.eq(repo)),
            None => query.filter(Column::RepoId.is_null()),
        };
        if let Some(agent) = agent_id {
            query = query.filter(Column::AgentId.eq(agent));
        }
        if later_turns_only {
            query = query.filter(Expr::exists(earlier_run_of_task()));
        }
        if given_room_only {
            query = query.filter(Column::RoomGrantedAt.is_not_null());
        }
        Ok(query
            .order_by_desc(Column::FinishedAt)
            .limit(row_limit(limit))
            .into_tuple::<Measured>()
            .all(&self.db.orm)
            .await?)
    }
}

/// A run (`p`) of the same task as `runs`, created before it, the times
/// compared as stored text.
fn earlier_run_of_task() -> SelectStatement {
    let earlier = Alias::new("p");
    Query::select()
        .expr(Expr::val(1))
        .from_as(Runs, earlier.clone())
        .and_where(Expr::col((earlier.clone(), Column::IssueId)).equals((Runs, Column::IssueId)))
        .and_where(Expr::col((earlier, Column::CreatedAt)).lt(Expr::col((Runs, Column::CreatedAt))))
        .to_owned()
}
