//! What an update reads before it takes the queue: the runner jobs it would
//! cut off.

use super::RunnerJobService;
use anyhow::Result;

/// A running runner job and the task it works for.
#[derive(sqlx::FromRow)]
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
        Ok(sqlx::query_as::<_, ActiveJob>(
            "select j.kind as job, i.issue_key as task
               from runner_jobs j
               left join issues i on i.id = j.issue_id
              where j.status = 'running' and j.claimed_at > ?
              order by j.claimed_at, j.id",
        )
        .bind(cutoff)
        .fetch_all(&self.db.pool)
        .await?)
    }
}
