//! The routine clock: what fires when its time has come.

use crate::engine::Engine;
use crate::routines::firing::Trigger;
use crate::routines::routine::{Routine, RoutineFiring};
use crate::services::{RoutineFiringService, RoutineService, RunnerJobService};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use sea_orm::TransactionTrait;
use std::sync::Arc;
use std::time::Duration as StdDuration;
use tokio::time;

/// How often the server looks for due routines.
const TICK: StdDuration = StdDuration::from_secs(30);

/// How long a firing may run before it is looked at as stuck.
const STUCK_AFTER_MINUTES: i64 = 30;

const UNCLAIMED: &str = "no runner picked the routine up within 30 minutes";
const NEVER_QUEUED: &str = "the server stopped before the routine's job was queued";

impl Engine {
    /// Fire every routine due at `now`, and end firings stuck for 30 minutes.
    /// Returns the firings this tick wrote. One routine's error is logged and
    /// the others still fire.
    pub async fn fire_due_routines(&self, now: DateTime<Utc>) -> Result<Vec<RoutineFiring>> {
        self.expire_stuck(now).await?;
        let mut fired = Vec::new();
        for routine in RoutineService::new(&self.db).due(now).await? {
            match self.fire_due(&routine, now).await {
                Ok(Some(firing)) => fired.push(firing),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(routine = %routine.id, "firing a routine failed: {error:#}")
                }
            }
        }
        Ok(fired)
    }

    /// The clock the server runs: every 30 seconds, whatever is due fires.
    pub async fn routine_loop(self: Arc<Self>) {
        let mut ticker = time::interval(TICK);
        loop {
            ticker.tick().await;
            if let Err(error) = self.fire_due_routines(Utc::now()).await {
                tracing::warn!("firing routines failed: {error:#}");
            }
        }
    }

    /// Move the routine's next run past `now`, then fire it once for the
    /// time it missed: any number of missed times make one firing. `None`
    /// when another tick moved it first.
    async fn fire_due(
        &self,
        routine: &Routine,
        now: DateTime<Utc>,
    ) -> Result<Option<RoutineFiring>> {
        let Some(due) = routine.next_fire_at else {
            return Ok(None);
        };
        let zone = self.time_zone_of(routine.workspace_id).await?;
        let next = routine.schedule()?.next_after(now, zone)?;
        if !RoutineService::new(&self.db)
            .claim_due(routine.id, due, next)
            .await?
        {
            return Ok(None);
        }
        let firing = self.fire(routine, Trigger::Schedule, due, now).await?;
        Ok(Some(firing))
    }

    /// End firings running for 30 minutes whose job never started. A job a
    /// runner claimed is left to `reap_lumi_jobs`, which ends it through
    /// `complete_job` and so reaches the firing.
    async fn expire_stuck(&self, now: DateTime<Utc>) -> Result<()> {
        let before = now - Duration::minutes(STUCK_AFTER_MINUTES);
        let jobs = RunnerJobService::new(&self.db);
        for firing in RoutineFiringService::new(&self.db).stuck(before).await? {
            let job = match firing.job_id {
                Some(id) => jobs.find(id).await?,
                None => None,
            };
            let tx = self.db.orm.begin().await?;
            let reason = match job {
                None => Some(NEVER_QUEUED),
                Some(job) if job.status == "queued" => {
                    RunnerJobService::expire_queued_in(&tx, job.id, UNCLAIMED)
                        .await?
                        .then_some(UNCLAIMED)
                }
                Some(_) => None,
            };
            if let Some(reason) = reason {
                RoutineFiringService::finish_in(&tx, firing.id, "failed", Some(reason), None)
                    .await?;
            }
            tx.commit().await?;
        }
        Ok(())
    }
}
