//! Turns a task is owed but never got.
//!
//! A turn starts when something happens to its task: a run finishing, a move,
//! a mention. A dispatch that was refused or lost, or a server that went down
//! between a run ending and the next one starting, leaves the task idle in a
//! status agents own with nothing left to wake it. The sweep here looks for
//! those tasks once at startup and then every minute, and starts the turn the
//! workflow still owes, exactly as a finished turn would have.

use anyhow::Result;
use chrono::{Duration, Utc};
use hulahoop_core::StopKind;
use std::time::Duration as StdDuration;
use uuid::Uuid;

use crate::engine::{Ended, Engine};
use crate::failures::kind::HOST_LOST;
use crate::services::{IssueService, RunService};
use std::sync::Arc;
use tokio::time;

/// How often the sweep looks again.
pub const RESUME_EVERY: StdDuration = StdDuration::from_secs(60);

/// A task touched more recently than this is left to the path that touched it:
/// a run that just finished is still being handed over, and a sweep that got
/// there first would start the agent that has just been served a second time.
const SETTLE_SECS: i64 = 60;

impl Engine {
    /// Start every turn the workflows owe and nothing is serving. Returns the
    /// tasks it started a turn for.
    ///
    /// A task whose newest run failed, timed out or was cancelled waits for a
    /// person, as it does everywhere else: starting another attempt by itself
    /// is how a broken task burns its turns. The one exception is a run the
    /// host lost: one whose stop kind is in [`HOST_LOST`] (the runner stopped
    /// heartbeating, which is what a restart looks like, the runner stopped
    /// it among others because the host was nearly out of memory, or the run
    /// could not reach Hulahoop's tools). That run is tried once more, with
    /// its turn given back; a second loss in a row goes to a person like any
    /// other failure. A lone run stopped for memory is not among them:
    /// restarting it would meet the same wall.
    pub async fn resume_owed_turns(&self) -> Result<Vec<Uuid>> {
        let settled = (Utc::now() - Duration::seconds(SETTLE_SECS)).to_rfc3339();
        // Statuses a person owns are filtered by `dispatch_if_agent_owns`; the
        // ones that can never take a turn are left out here.
        let candidates = IssueService::new(&self.db).idle_since(&settled).await?;

        let mut started = Vec::new();
        for issue_id in candidates {
            match self.resume_one(issue_id).await {
                Ok(true) => started.push(issue_id),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%issue_id, %error, "could not start a turn the task is owed");
                }
            }
        }
        Ok(started)
    }

    async fn resume_one(&self, issue_id: Uuid) -> Result<bool> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        // Only a turn the workflow names: with nobody named, a dispatch falls
        // back to the project's binding, which is a guess the sweep must not make.
        if self.next_turn_agent(&issue).await?.is_none() {
            return Ok(false);
        }
        if self.runs_since_cap(&issue).await? >= hulahoop_core::RUNS_PER_ISSUE {
            return Ok(false);
        }

        let newest = RunService::new(&self.db)
            .newest_two_with_loss(issue_id, HOST_LOST.map(StopKind::as_str))
            .await?;
        let lost = match newest.first() {
            None => false,
            Some((_, status, _)) if status == "succeeded" => false,
            Some((_, status, lost)) if status == "failed" && *lost => {
                let lost_twice = newest
                    .get(1)
                    .is_some_and(|(_, status, lost)| status == "failed" && *lost);
                if lost_twice {
                    // Two in a row is not a passing fault of the host: a
                    // person hears of it.
                    if let Some(run) = RunService::new(&self.db).newest_of_issue(issue_id).await? {
                        self.hand_failure_to_person(run.id, Ended::default())
                            .await?;
                    }
                    return Ok(false);
                }
                true
            }
            Some(_) => return Ok(false),
        };

        if lost {
            // The lost run spent a turn its agent never got to finish.
            let (agent_id, _, _) = newest[0];
            self.refund_turn(issue_id, agent_id).await;
        }
        let before = self.live_run_id(issue_id).await?;
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        Box::pin(self.dispatch_if_agent_owns(&issue)).await?;
        let after = self.live_run_id(issue_id).await?;
        let resumed = after.is_some() && after != before;
        if resumed {
            tracing::info!(issue = %issue.issue_key, lost, "started a turn the task was owed");
        }
        Ok(resumed)
    }

    async fn live_run_id(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        Ok(RunService::new(&self.db)
            .live_on(issue_id)
            .await?
            .map(|run| run.id))
    }

    /// The sweep's loop: once right away, so a restart picks up where the last
    /// process left off, then every [`RESUME_EVERY`].
    pub async fn resume_loop(self: Arc<Self>) {
        let mut ticker = time::interval(RESUME_EVERY);
        loop {
            ticker.tick().await;
            if let Err(error) = self.resume_owed_turns().await {
                tracing::warn!(%error, "looking for owed turns failed");
            }
        }
    }
}

#[cfg(test)]
mod tests;
