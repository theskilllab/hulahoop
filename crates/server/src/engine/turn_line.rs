//! Which turn a task's status is on, as the task panel's turn line reads it.

use super::*;

/// The turn a task's status is on, or None when no turn line applies.
///
/// A dispatched run spends its turn in the write that creates it, so while a
/// run is live `turns_used` already counts it. A run started by hand, or the
/// retry of a failed turn, spends nothing; `max(_, 1)` keeps a hand-started
/// first run at turn one. Between runs the line shows the next turn, but only
/// while the workflow still owes someone one (`owed`).
pub(crate) fn turn_number(
    status: IssueStatus,
    turns_used: i64,
    live: bool,
    owed: bool,
) -> Option<i64> {
    let held = matches!(
        status,
        IssueStatus::Blocked | IssueStatus::Done | IssueStatus::Cancelled
    );
    match (held, live, owed) {
        (true, _, _) => None,
        (false, true, _) => Some(turns_used.max(1)),
        (false, false, true) => Some(turns_used + 1),
        (false, false, false) => None,
    }
}

impl Engine {
    /// The turn this task's status is on: the live run's, or the next one's.
    /// None when the task is held by a person or nobody is owed a turn.
    pub async fn turn_number(&self, issue: &Issue) -> Result<Option<i64>> {
        let live = RunService::new(&self.db).live_on(issue.id).await?.is_some();
        let owed = self.next_turn_agent(issue).await?.is_some();
        Ok(turn_number(
            issue.status_enum(),
            issue.turns_used,
            live,
            owed,
        ))
    }
}
