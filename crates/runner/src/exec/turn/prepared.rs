//! How long a run took to get ready for its agent, step by step: the times
//! a person reads to see where the wait between an answer and the agent's
//! first output went.

use super::*;
use serde_json::Map;
use std::time::Duration;

/// A step a run takes before its agent starts, in the order it takes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Fetch,
    References,
    Checkout,
    Environment,
    Setup,
    Home,
}

impl Step {
    /// The step's name in the event and the log line.
    fn name(self) -> &'static str {
        match self {
            Step::Fetch => "fetch",
            Step::References => "references",
            Step::Checkout => "checkout",
            Step::Environment => "environment",
            Step::Setup => "setup",
            Step::Home => "home",
        }
    }
}

/// A timer with laps: each lap gives its step all the time since the
/// previous one, so the steps add up to the total.
pub(in crate::exec) struct Prepared {
    mark: Instant,
    laps: Vec<(Step, Duration)>,
}

impl Prepared {
    /// A timer started now, with no laps.
    pub(super) fn start() -> Self {
        Self {
            mark: Instant::now(),
            laps: Vec::new(),
        }
    }

    /// A timer whose laps were already taken, for tests.
    #[cfg(test)]
    pub(super) fn from_laps(laps: &[(Step, Duration)]) -> Self {
        Self {
            mark: Instant::now(),
            laps: laps.to_vec(),
        }
    }

    /// Ends `step`: it gets all the time since the previous lap.
    pub(super) fn lap(&mut self, step: Step) {
        let now = Instant::now();
        self.laps.push((step, now - self.mark));
        self.mark = now;
    }

    /// Whole milliseconds over every step, the same figure as `total_ms`.
    fn total_ms(&self) -> u64 {
        self.laps.iter().map(|(_, took)| millis(*took)).sum()
    }

    /// The `prepared` event's payload: `ms` per step that ran and `total_ms`.
    pub(super) fn payload(&self) -> Value {
        let ms: Map<String, Value> = self
            .laps
            .iter()
            .map(|(step, took)| (step.name().to_string(), json!(millis(*took))))
            .collect();
        json!({ "ms": ms, "total_ms": self.total_ms() })
    }

    /// The run log's line, `Prepared in 14.2 s: fetch 2.1 s, …, home 0.4 s.`
    pub(super) fn line(&self) -> String {
        let steps: Vec<String> = self
            .laps
            .iter()
            .map(|(step, took)| format!("{} {}", step.name(), seconds(*took)))
            .collect();
        format!(
            "Prepared in {}: {}.",
            seconds(Duration::from_millis(self.total_ms())),
            steps.join(", ")
        )
    }
}

/// Whether the run has reference repositories to prepare: only then is
/// `references` a step it took.
pub(super) fn has_references(spec: &Value) -> bool {
    spec["project_repos"]
        .as_array()
        .is_some_and(|repos| !repos.is_empty())
}

/// Whole milliseconds, summed per step so `total_ms` is exactly their sum.
fn millis(took: Duration) -> u64 {
    u64::try_from(took.as_millis()).unwrap_or(u64::MAX)
}

fn seconds(took: Duration) -> String {
    format!("{:.1} s", took.as_secs_f64())
}

impl Executor {
    /// Posts the `prepared` event and its log line, best-effort like the
    /// other events around the start of a turn.
    pub(super) async fn say_prepared(&self, run_id: &str, prepared: &Prepared) {
        self.client
            .event(run_id, "prepared", prepared.payload())
            .await
            .ok();
        self.client
            .event(run_id, "stderr", json!({ "line": prepared.line() }))
            .await
            .ok();
    }
}

#[cfg(test)]
mod tests;
