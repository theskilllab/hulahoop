//! What follows a failed run: Hulahoop's own reading of why it failed, the
//! decision model's when one is connected, and the fixed remedy for the
//! reading.
//!
//! The model only reads. What each reading leads to is the table in
//! [`remedy_for`], and every remedy that runs a turn again is bounded along
//! the chain of runs Hulahoop started by itself (`docs/DECISIONS.md`).

use crate::decision;
use crate::engine::Ended;
use crate::model::Run;
use chrono::{DateTime, Utc};
use hulahoop_core::{RunStatus, SETUP_FAILURE_OPENING};
use std::time::Duration;
use uuid::Uuid;

mod act;
mod evidence;
mod read;

/// How the runner's memory guard opens the error of a run it stopped among
/// others: `hulahoop_runner::resources::QUEUED_STOP_OPENS`.
const QUEUED_STOP_OPENS: &str = "the host ran out of memory";
/// How it opens the error of the only run it stopped:
/// `hulahoop_runner::resources::LONE_STOP_OPENS`.
const LONE_STOP_OPENS: &str = "this run was stopped because the host ran out of memory";

/// What Hulahoop does about a reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Remedy {
    /// Run the turn again now.
    Again,
    /// Run the turn again once the host has the larger memory it needs.
    AgainWithMemory,
    /// Run the turn again after a wait.
    AgainAfter,
    /// Never run again by itself: block the task for a person.
    TellPerson,
    /// What Hulahoop did before failures were read.
    Today,
}

impl Remedy {
    /// The name stored in `run_remedies.remedy`.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Remedy::Again => "again",
            Remedy::AgainWithMemory => "again_with_memory",
            Remedy::AgainAfter => "again_after",
            Remedy::TellPerson => "tell_person",
            Remedy::Today => "today",
        }
    }

    /// Whether the remedy starts the turn again.
    fn runs_again(self) -> bool {
        matches!(
            self,
            Remedy::Again | Remedy::AgainWithMemory | Remedy::AgainAfter
        )
    }
}

/// The remedy for a category of [`decision::FAILURES`].
pub(crate) fn remedy_for(category: &str) -> Remedy {
    match category {
        "auth" => Remedy::Again,
        "out_of_memory" => Remedy::AgainWithMemory,
        "rate_limit" | "network" => Remedy::AgainAfter,
        "setup" | "conflict" | "task" => Remedy::TellPerson,
        _ => Remedy::Today,
    }
}

/// How many times a remedy may run a turn again along one chain of
/// automatic runs.
pub(crate) fn bound(remedy: Remedy) -> usize {
    match remedy {
        Remedy::Again | Remedy::AgainWithMemory => 1,
        Remedy::AgainAfter => 2,
        Remedy::TellPerson | Remedy::Today => 0,
    }
}

/// How long the `nth` wait (from zero) of [`Remedy::AgainAfter`] lasts.
pub(crate) fn wait(nth: usize) -> Duration {
    let minutes = if nth == 0 { 2 } else { 10 };
    Duration::from_secs(minutes * 60)
}

/// Who read a failure.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Source {
    /// Hulahoop's own reading, certain.
    Own,
    /// The decision model's, sure enough to act on.
    Model {
        decision: Uuid,
        model: String,
        probability: f64,
    },
}

/// Why a run failed, as read by Hulahoop or by the decision model.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FailureReading {
    /// A category of [`decision::FAILURES`].
    pub category: String,
    pub source: Source,
}

impl FailureReading {
    /// `own` or `model`, as `run_remedies.source` stores it.
    fn source_name(&self) -> &'static str {
        match self.source {
            Source::Own => "own",
            Source::Model { .. } => "model",
        }
    }

    /// The decision the reading came from, when it was the model's.
    fn decision(&self) -> Option<Uuid> {
        match self.source {
            Source::Own => None,
            Source::Model { decision, .. } => Some(decision),
        }
    }

    /// Who read it, as the task says it: "Hulahoop's own reading" or
    /// "Jev, 98%".
    pub(crate) fn who(&self) -> String {
        match &self.source {
            Source::Own => "Hulahoop's own reading".to_string(),
            Source::Model {
                model, probability, ..
            } => format!(
                "{}, {:.0}%",
                decision::short_name(model),
                (probability * 100.0).round()
            ),
        }
    }

    /// The line a person's note gains for a reading the model made:
    /// "Read as: the task cannot be done as written (Jev, 90%)."
    pub(crate) fn read_as(&self) -> Option<String> {
        if self.source == Source::Own {
            return None;
        }
        let phrase = match self.category.as_str() {
            "setup" => "the checkout could not be set up",
            "conflict" => "a version-control conflict",
            "task" => "the task cannot be done as written",
            _ => return None,
        };
        Some(format!("Read as: {phrase} ({}).", self.who()))
    }
}

/// Hulahoop's own reading of a failed run: only what it can be certain of.
/// A keyword match on the error is not certain and is left to the model.
pub(crate) fn own_reading(run: &Run, ended: Ended) -> Option<&'static str> {
    if run.status == RunStatus::TimedOut.as_str() {
        return Some("timeout");
    }
    if ended.session_expired {
        return Some("auth");
    }
    let error = run.error.as_deref().unwrap_or_default();
    if error.starts_with(QUEUED_STOP_OPENS) || error.starts_with(LONE_STOP_OPENS) {
        return Some("out_of_memory");
    }
    if error.starts_with(SETUP_FAILURE_OPENING) {
        return Some("setup");
    }
    None
}

/// The task's line for a turn Hulahoop ran again by itself.
fn ran_again_line(
    reading: &FailureReading,
    memory_floor: Option<i64>,
    at: Option<DateTime<Utc>>,
) -> String {
    let at = at
        .map(|at| at.format("%H:%M").to_string())
        .unwrap_or_default();
    let phrase = match reading.category.as_str() {
        "auth" => "the sign-in had expired".to_string(),
        "out_of_memory" => format!(
            "it ran out of memory; it starts when about {} GB is free",
            gigabytes(memory_floor.unwrap_or_default())
        ),
        "rate_limit" => format!("the provider asked to slow down; it starts at {at} UTC"),
        _ => format!("a passing fault outside the task; it starts at {at} UTC"),
    };
    format!(
        "Ran again by itself: {phrase} ({}). Cancel the run to stop it.",
        reading.who()
    )
}

/// Bytes as whole gigabytes, rounded up.
fn gigabytes(bytes: i64) -> i64 {
    const GIB: i64 = 1 << 30;
    (bytes.max(0) + GIB - 1) / GIB
}

#[cfg(test)]
mod tests;
