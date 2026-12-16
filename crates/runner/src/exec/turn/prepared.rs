//! How long a run took to get ready for its agent, step by step: the times
//! a person reads to see where the wait between an answer and the agent's
//! first output went.

use serde_json::Value;
use std::time::{Duration, Instant};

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

/// A timer with laps: each lap gives its step all the time since the
/// previous one, so the steps add up to the total.
pub(super) struct Prepared {
    mark: Instant,
    laps: Vec<(Step, Duration)>,
}

impl Prepared {
    /// A timer whose laps were already taken, for tests.
    #[cfg(test)]
    pub(super) fn from_laps(laps: &[(Step, Duration)]) -> Self {
        let _ = laps;
        todo!("the Developer writes this")
    }

    /// The `prepared` event's payload: `ms` per step that ran and `total_ms`.
    pub(super) fn payload(&self) -> Value {
        let _ = (&self.mark, &self.laps);
        todo!("the Developer writes this")
    }

    /// The run log's line, `Prepared in 14.2 s: fetch 2.1 s, …, home 0.4 s.`
    pub(super) fn line(&self) -> String {
        todo!("the Developer writes this")
    }
}

#[cfg(test)]
mod tests;
