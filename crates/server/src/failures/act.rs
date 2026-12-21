//! Acting on a failed run's reading: the remedy of [`remedy_for`], within
//! its bound, or what Hulahoop did before failures were read.

use super::{
    asked_first_line, bound, kind, ran_again_line, remedy_for, wait, FailureReading, Remedy,
};
use crate::engine::{Ended, Engine};
use crate::model::Run;
use crate::moments::moment;
use crate::services::remedies::NewRemedy;
use crate::services::runs::Hold;
use crate::services::{IssueService, RemedyService, RunService};
use crate::waits::Asked;
use anyhow::{bail, Result};
use chrono::{Duration, Utc};
use hulahoop_core::{AuthorType, IssueEvent, StopKind};
use uuid::Uuid;

impl Engine {
    /// Reads why `run` failed, then acts on the reading.
    pub(crate) async fn settle_failure(&self, run: &Run, ended: Ended) {
        let reading = self.read_failed_run(run, ended).await;
        self.act_on_failure(run, ended, reading).await;
    }

    /// What follows a run that ended without finishing its turn, once it is
    /// read: the reading's remedy, or with none, what Hulahoop always did.
    pub(crate) async fn act_on_failure(
        &self,
        run: &Run,
        ended: Ended,
        reading: Option<FailureReading>,
    ) {
        let run = RunService::new(&self.db)
            .get(run.id)
            .await
            .unwrap_or_else(|_| run.clone());
        let remedy = reading
            .as_ref()
            .map_or(Remedy::Today, |reading| remedy_for(&reading.category));
        match reading {
            Some(reading) if remedy == Remedy::TellPerson => {
                self.record_remedy(&run, &reading, remedy, None).await;
                self.block_for_person(&run, ended, Some(&reading)).await;
            }
            Some(reading) if remedy.runs_again() => {
                self.run_again(&run, ended, &reading, remedy).await;
            }
            _ => self.as_before(&run, ended).await,
        }
    }

    /// What Hulahoop did before failures were read. A run the host cut short
    /// is left for the sweep, which tries it once more by itself
    /// (`resume_owed_turns`). Any other goes to a person.
    async fn as_before(&self, run: &Run, ended: Ended) {
        if kind::host_lost(run.stop()) {
            let _ = self.transition(run.issue_id, IssueEvent::CancelRun).await;
            return;
        }
        self.block_for_person(run, ended, None).await;
    }

    /// Block the task for a person, or leave it where it is when it cannot
    /// be blocked.
    async fn block_for_person(&self, run: &Run, ended: Ended, reading: Option<&FailureReading>) {
        if let Err(error) = self.hand_failure_read(run.id, ended, reading).await {
            tracing::warn!(run = %run.id, "handing a failed run to a person: {error:#}");
            let _ = self.transition(run.issue_id, IssueEvent::CancelRun).await;
        }
    }

    /// Run the turn again for `remedy`, unless the runs Hulahoop already
    /// started by itself used up its bound or the run cannot start.
    async fn run_again(&self, run: &Run, ended: Ended, reading: &FailureReading, remedy: Remedy) {
        let chain = RemedyService::new(&self.db)
            .chain(run.id)
            .await
            .unwrap_or_default();
        let ended = Ended {
            ran_again: chain.len() as u32,
            ..ended
        };
        let used = chain.iter().filter(|kind| *kind == remedy.as_str()).count();
        if used >= bound(remedy) {
            self.block_for_person(run, ended, None).await;
            return;
        }
        let hold = self.hold_for(run, remedy, used).await;
        match self.start_remedy(run, hold.clone()).await {
            Ok(next) => {
                self.record_remedy(run, reading, remedy, Some(next.id))
                    .await;
                let line = if run.stop() == Some(StopKind::OverAllowance) {
                    asked_first_line(reading)
                } else {
                    ran_again_line(reading, hold.memory_floor_bytes, hold.not_before)
                };
                let said = self
                    .comment_on_run(
                        run.issue_id,
                        AuthorType::Server,
                        None,
                        &line,
                        false,
                        Some(run.id),
                    )
                    .await;
                if let Err(error) = said {
                    tracing::warn!(run = %run.id, "saying a turn was run again: {error:#}");
                }
            }
            Err(error) => {
                tracing::info!(run = %run.id, "a failed turn could not run again by itself: {error:#}");
                self.as_before(run, ended).await;
            }
        }
    }

    /// What keeps the run started again waiting: a larger memory need, or a
    /// time. `used` is how often this remedy already ran the turn again.
    /// A light run stopped over its allowance gets no memory floor: its next
    /// try is told to ask for build room instead.
    async fn hold_for(&self, run: &Run, remedy: Remedy, used: usize) -> Hold {
        if run.stop() == Some(StopKind::OverAllowance) {
            return Hold::default();
        }
        match remedy {
            Remedy::AgainWithMemory => {
                let predicted = self
                    .predict_need(run)
                    .await
                    .map_or(0, |need| need.memory_bytes as i64);
                let used = run.peak_memory_bytes.unwrap_or_default().max(predicted);
                Hold {
                    memory_floor_bytes: Some(used * 3 / 2),
                    ..Hold::default()
                }
            }
            Remedy::AgainAfter => {
                let wait = Duration::from_std(wait(used)).unwrap_or_default();
                let at = Utc::now() + wait;
                Hold {
                    not_before: Some(at),
                    wait_reason: Some(format!("Tries again at {}", moment(at))),
                    ..Hold::default()
                }
            }
            _ => Hold::default(),
        }
    }

    /// Start the failed run's agent once more on the same turn, spending no
    /// turn. Only a task still in a status agents work is started.
    async fn start_remedy(&self, run: &Run, hold: Hold) -> Result<Run> {
        let issue = IssueService::new(&self.db).get(run.issue_id).await?;
        if !issue.status_enum().is_active() {
            bail!("the task is {}", issue.status_enum());
        }
        Box::pin(self.start_run_spending(
            run.issue_id,
            Some(run.agent_id),
            run.parent_run_id,
            false,
            Asked::Again,
            Some(hold),
        ))
        .await
    }

    async fn record_remedy(
        &self,
        run: &Run,
        reading: &FailureReading,
        remedy: Remedy,
        next: Option<Uuid>,
    ) {
        let recorded = RemedyService::new(&self.db)
            .record(NewRemedy {
                run_id: run.id,
                issue_id: run.issue_id,
                reading: &reading.category,
                source: reading.source_name(),
                decision_id: reading.decision(),
                remedy: remedy.as_str(),
                next_run_id: next,
            })
            .await;
        if let Err(error) = recorded {
            tracing::warn!(run = %run.id, "recording a failure's remedy: {error:#}");
        }
    }
}
