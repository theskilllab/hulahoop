//! What the scheduler reads and writes: the queue of runs, the claim that
//! hands one to a runner, why a run waits, and what finished runs measured.
//! Which run goes next and what it is expected to need is decided in
//! `capacity.rs`.

use super::rooms::WAITS_FOR_ROOM;
use super::RunService;
use crate::capacity::reason::Wait;
use crate::model::Run;
use anyhow::Result;
use chrono::Utc;
use sqlx::{AssertSqlSafe, FromRow};
use uuid::Uuid;

/// What a finished run measured: peak memory in bytes, processor cores,
/// growth on disk in bytes, the peak of its largest process, and the cores it
/// was allowed.
pub type Measured = (i64, f64, i64, Option<i64>, Option<f64>);

/// Where the task of a queued run stands, as stored.
#[derive(FromRow)]
pub struct QueuedTask {
    pub run_id: Uuid,
    pub issue_key: String,
    pub status: String,
    pub priority: String,
    /// The target date of the task's milestone.
    pub target_date: Option<String>,
    /// The parent the task is a sub-task of.
    pub parent_id: Option<Uuid>,
    /// Its position among the parent's sub-tasks.
    pub position: Option<i64>,
    /// The parent's priority, for a sub-task.
    pub parent_priority: Option<String>,
    /// Whether the family the task is a sub-task of is underway.
    pub family_underway: bool,
    /// When the task's piece of work entered the line: the parent's place
    /// for a sub-task, the task's own otherwise (RFC 3339).
    pub line_entered_at: Option<String>,
    /// The target date of the parent's milestone, for a sub-task.
    pub parent_target_date: Option<String>,
}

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
    /// The queued runs, in no particular order.
    pub async fn queued(&self) -> Result<Vec<Run>> {
        Ok(
            sqlx::query_as::<_, Run>("select * from runs where status = 'queued'")
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// The run that has been queued longest, of those not held until later.
    pub async fn oldest_queued(&self) -> Result<Option<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where status = 'queued' and (not_before is null or not_before <= ?)
              order by created_at limit 1",
        )
        .bind(Utc::now().to_rfc3339())
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The task of every queued run, with its milestone's date, its place
    /// among its parent's sub-tasks, the parent's priority and date, whether
    /// the family is underway and the piece's place in the line.
    pub async fn queued_tasks(&self) -> Result<Vec<QueuedTask>> {
        Ok(
            sqlx::query_as::<_, QueuedTask>(AssertSqlSafe(tasks_sql("r.status = 'queued'")))
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// How many runs a runner has going, by the table.
    pub async fn running_on(&self, runner_id: &str) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from runs where status = 'running' and runner_id = ?",
        )
        .bind(runner_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The runs a runner has going.
    pub async fn running_on_runner(&self, runner_id: &str) -> Result<Vec<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where status = 'running' and runner_id = ?",
        )
        .bind(runner_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The tasks that have a run going.
    pub async fn tasks_with_a_running_run(&self) -> Result<Vec<Uuid>> {
        Ok(
            sqlx::query_scalar("select issue_id from runs where status = 'running'")
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// How many runs are going and how many wait: `(running, waiting)`. A
    /// run that waits for build room waits, though it is running.
    pub async fn going_and_waiting(&self) -> Result<(i64, i64)> {
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "select coalesce(sum(status = 'running' and not ({WAITS_FOR_ROOM})), 0),
                    coalesce(sum(status = 'queued' or ({WAITS_FOR_ROOM})), 0) from runs"
        )))
        .fetch_one(&self.db.pool)
        .await?)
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
        let updated = sqlx::query(
            "update runs set status = 'running', runner_id = ?, claimed_at = ?, started_at = ?, last_heartbeat_at = ?, wait_reason = null, wait_detail = null, allowance_bytes = ? where id = ? and status = 'queued'",
        )
        .bind(runner_id)
        .bind(&now)
        .bind(&now)
        .bind(&now)
        .bind(allowance)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// Say why a queued run waits, with the breakdown its tooltip shows. The
    /// row is written only when either changed, so a runner polling every
    /// second does not rewrite it every second.
    pub async fn set_wait(&self, id: Uuid, wait: &Wait) -> Result<()> {
        sqlx::query(
            "update runs set wait_reason = ?, wait_detail = ?
              where id = ? and status = 'queued'
                and (wait_reason is not ? or wait_detail is not ?)",
        )
        .bind(&wait.reason)
        .bind(&wait.detail)
        .bind(id)
        .bind(&wait.reason)
        .bind(&wait.detail)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Say why every queued run waits, when one reason holds them all; such
    /// a reason has no breakdown. A run held until later keeps its own
    /// reason.
    pub async fn set_wait_reason_for_all(&self, reason: &str) -> Result<()> {
        sqlx::query(
            "update runs set wait_reason = ?, wait_detail = null
              where status = 'queued' and (wait_reason is not ? or wait_detail is not null)
                and (not_before is null or not_before <= ?)",
        )
        .bind(reason)
        .bind(reason)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record what a runner measured of a run. A measure it did not send
    /// keeps what was there. Growth below zero (a turn that deleted more than
    /// it built) is stored as none, and only the scope this reader knows is
    /// kept: an unknown word must not pass for a measure fit to predict from.
    pub async fn record_resources(&self, id: Uuid, measured: Resources<'_>) -> Result<()> {
        sqlx::query(
            "update runs set peak_memory_bytes = coalesce(?, peak_memory_bytes),
                cpu_cores = coalesce(?, cpu_cores),
                disk_growth_bytes = coalesce(?, disk_growth_bytes),
                resource_scope = ?, peak_process_bytes = ?, cores_allowed = ?
              where id = ?",
        )
        .bind(measured.peak_memory_bytes.map(|bytes| bytes.max(0)))
        .bind(
            measured
                .cpu_cores
                .filter(|cores| cores.is_finite())
                .map(|cores| cores.max(0.0)),
        )
        .bind(measured.disk_growth_bytes.map(|bytes| bytes.max(0)))
        .bind(measured.resource_scope.filter(|scope| *scope == "tree"))
        .bind(measured.peak_process_bytes.map(|bytes| bytes.max(0)))
        .bind(
            measured
                .cores_allowed
                .filter(|cores| cores.is_finite() && *cores >= 1.0),
        )
        .bind(id)
        .execute(&self.db.pool)
        .await?;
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
        let mut sql = String::from(
            "select r.peak_memory_bytes, r.cpu_cores, r.disk_growth_bytes,
                    r.peak_process_bytes, r.cores_allowed from runs r
              where r.peak_memory_bytes is not null and r.cpu_cores is not null
                and r.disk_growth_bytes is not null and r.finished_at is not null
                and r.resource_scope = 'tree'",
        );
        sql.push_str(if repo_id.is_some() {
            " and r.repo_id = ?"
        } else {
            " and r.repo_id is null"
        });
        if agent_id.is_some() {
            sql.push_str(" and r.agent_id = ?");
        }
        if later_turns_only {
            sql.push_str(
                " and exists (select 1 from runs p where p.issue_id = r.issue_id and p.created_at < r.created_at)",
            );
        }
        if given_room_only {
            sql.push_str(" and r.room_granted_at is not null");
        }
        sql.push_str(" order by r.finished_at desc limit ?");
        let mut query = sqlx::query_as::<_, Measured>(AssertSqlSafe(sql));
        if let Some(repo) = repo_id {
            query = query.bind(repo);
        }
        if let Some(agent) = agent_id {
            query = query.bind(agent);
        }
        Ok(query.bind(limit).fetch_all(&self.db.pool).await?)
    }

    /// The commit a failed attempt at the same turn left: the run just before
    /// this one on the task, when the same agent ran it, it failed or ran out
    /// of time, and it reported what it had changed. A run a person cancelled
    /// is not carried on from.
    pub async fn unfinished_before(&self, run: &Run) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "select head_revision from runs
              where agent_id = ? and status in ('failed', 'timed_out') and head_revision is not null
                and id = (select id from runs where issue_id = ? and id != ?
                           and created_at <= (select created_at from runs where id = ?)
                           order by created_at desc limit 1)",
        )
        .bind(run.agent_id)
        .bind(run.issue_id)
        .bind(run.id)
        .bind(run.id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// When the run before this one on the same task was created, as stored.
    pub async fn previous_created_at(&self, run: &Run) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "select max(created_at) from runs where issue_id = ? and id != ?
                and created_at <= (select created_at from runs where id = ?)",
        )
        .bind(run.issue_id)
        .bind(run.id)
        .bind(run.id)
        .fetch_one(&self.db.pool)
        .await?)
    }
}

/// Whether the family of the parent `p` is underway: the parent has not
/// finished and one of its sub-tasks was worked on (a claimed run, or merged
/// or Done). It states the same rule as `IssueLinkService::family_underway`,
/// as text until the queue is typed in runs, part 2.
pub(crate) const FAMILY_UNDERWAY: &str = "(p.merged_at is null and p.status not in ('done', 'cancelled')
  and exists (select 1 from issue_links fl join issues c on c.id = fl.issue_id
               where fl.linked_id = p.id and fl.kind = 'part_of'
                 and (c.merged_at is not null or c.status = 'done'
                      or exists (select 1 from runs fr where fr.issue_id = c.id and fr.started_at is not null))))";

/// The select and joins that read where the task of a run stands, for the
/// runs that meet `condition` (on `r`, the run).
pub(super) fn tasks_sql(condition: &str) -> String {
    format!(
        "select r.id as run_id, i.issue_key, i.status, i.priority, m.target_date,
                l.linked_id as parent_id, l.position, p.priority as parent_priority,
                (p.id is not null and {FAMILY_UNDERWAY}) as family_underway,
                coalesce(p.line_entered_at, i.line_entered_at) as line_entered_at,
                pm.target_date as parent_target_date
           from runs r join issues i on i.id = r.issue_id
           left join milestones m on m.id = i.milestone_id
           left join issue_links l on l.issue_id = i.id and l.kind = 'part_of'
           left join issues p on p.id = l.linked_id
           left join milestones pm on pm.id = p.milestone_id
          where {condition}"
    )
}
