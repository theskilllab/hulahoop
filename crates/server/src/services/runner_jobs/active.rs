//! What an update reads before it takes the queue: the runner jobs it would
//! cut off.

use super::RunnerJobService;
use anyhow::Result;
use hulahoop_entity::issues;
use hulahoop_entity::prelude::RunnerJobs;
use hulahoop_entity::runner_jobs::{Column, Relation};
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect, RelationTrait,
};

/// A running runner job and the task it works for.
pub struct ActiveJob {
    /// The job's kind, such as `fetch`.
    pub job: String,
    /// The task's key; none when the job has no task or the task is gone.
    pub task: Option<String>,
}

impl RunnerJobService<'_> {
    /// Every job running and claimed after `cutoff` (RFC 3339), oldest claim
    /// first.
    pub async fn running_since(&self, cutoff: &str) -> Result<Vec<ActiveJob>> {
        let rows: Vec<(String, Option<String>)> = RunnerJobs::find()
            .select_only()
            .column(Column::Kind)
            .column(issues::Column::IssueKey)
            .join(JoinType::LeftJoin, Relation::Issues.def())
            .filter(Column::Status.eq("running"))
            .filter(Column::ClaimedAt.gt(cutoff))
            .order_by_asc(Column::ClaimedAt)
            .order_by_asc(Column::Id)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(job, task)| ActiveJob { job, task })
            .collect())
    }
}
