//! The hold an update takes on the queue while it swaps the binary: no run or
//! runner job is handed out until the hold is released or expires.

use super::Engine;
use crate::services::{RunService, RunnerJobService};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use tokio::sync::RwLockReadGuard;

/// The wait reason every queued run shows while the queue is held.
pub(crate) const UPDATE_WAIT: &str = "Waiting for an update of Hulahoop to finish";
/// How long a hold lasts, so an update that dies half way does not stop the
/// queue for good.
const HOLD_SECS: i64 = 600;
/// A runner job has no heartbeat, so one cut off by a crash stays running for
/// ever; past this age after its claim it no longer keeps an update out. It
/// covers the longest honest job, the first clone of a large repository.
const ACTIVE_JOB_MINUTES: i64 = 30;

/// One piece of work an update would cut off.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Active {
    /// A running turn, by its task's key and title and its agent's name.
    Run {
        task: String,
        title: String,
        agent: String,
    },
    /// A running runner job, by its kind and its task's key when it has one.
    Job { job: String, task: Option<String> },
}

/// What an update is told: the release this server runs, whether the queue
/// is held, and what is active.
#[derive(Serialize)]
pub struct UpdateStatus {
    pub version: Option<String>,
    pub held: bool,
    pub active: Vec<Active>,
}

/// Whether `hold` stands at this moment; an expired one does not.
fn standing(hold: Option<DateTime<Utc>>) -> bool {
    hold.is_some_and(|until| until > Utc::now())
}

impl Engine {
    /// The read side of the hold, for a claim to keep while it hands out
    /// work. None while a hold stands; the queued runs then say why.
    pub async fn claiming(&self) -> Option<RwLockReadGuard<'_, Option<DateTime<Utc>>>> {
        let guard = self.update_hold.read().await;
        if !standing(*guard) {
            return Some(guard);
        }
        drop(guard);
        // The hold must hold whether or not the reason shows.
        if let Err(error) = RunService::new(&self.db)
            .set_wait_reason_for_all(UPDATE_WAIT)
            .await
        {
            tracing::warn!("showing the update's wait reason failed: {error:#}");
        }
        None
    }

    /// Hold the queue for an update when nothing is active. When something
    /// is, no hold is left behind and the answer names it.
    pub async fn hold_for_update(&self) -> Result<UpdateStatus> {
        let mut hold = self.update_hold.write().await;
        let active = self.active().await?;
        let held = active.is_empty();
        *hold = held.then(|| Utc::now() + Duration::seconds(HOLD_SECS));
        Ok(self.status(held, active))
    }

    /// End the hold and take its wait reason off the queued runs.
    pub async fn release_update_hold(&self) -> Result<()> {
        *self.update_hold.write().await = None;
        RunService::new(&self.db)
            .clear_wait_reason(UPDATE_WAIT)
            .await
    }

    /// The release, whether the queue is held and what is active, changing
    /// nothing.
    pub async fn update_status(&self) -> Result<UpdateStatus> {
        let held = standing(*self.update_hold.read().await);
        Ok(self.status(held, self.active().await?))
    }

    fn status(&self, held: bool, active: Vec<Active>) -> UpdateStatus {
        UpdateStatus {
            version: self.release.clone(),
            held,
            active,
        }
    }

    /// The running runs, then the runner jobs claimed recently enough to count.
    async fn active(&self) -> Result<Vec<Active>> {
        let runs = RunService::new(&self.db).running_with_task().await?;
        let cutoff = (Utc::now() - Duration::minutes(ACTIVE_JOB_MINUTES)).to_rfc3339();
        let jobs = RunnerJobService::new(&self.db)
            .running_since(&cutoff)
            .await?;
        let runs = runs.into_iter().map(|run| Active::Run {
            task: run.task,
            title: run.title,
            agent: run.agent,
        });
        let jobs = jobs.into_iter().map(|job| Active::Job {
            job: job.job,
            task: job.task,
        });
        Ok(runs.chain(jobs).collect())
    }
}
