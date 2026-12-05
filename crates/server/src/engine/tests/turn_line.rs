//! The rule for which turn a task's status is on, as the task panel shows it.

use crate::engine::turn_line::turn_number;
use hulahoop_core::IssueStatus;

const LIVE: bool = true;
const NO_RUN: bool = false;
const OWED: bool = true;
const NOT_OWED: bool = false;

/// A dispatched run spends its turn when it is created, so a live run is the
/// turn already counted.
#[test]
fn a_live_run_is_the_turn_already_counted() {
    assert_eq!(turn_number(IssueStatus::InProgress, 1, LIVE, OWED), Some(1));
    assert_eq!(
        turn_number(IssueStatus::InProgress, 1, LIVE, NOT_OWED),
        Some(1)
    );
    assert_eq!(turn_number(IssueStatus::InProgress, 4, LIVE, OWED), Some(4));
}

/// A run started by hand spends no turn; the first one is still turn one.
#[test]
fn a_live_run_with_no_turn_spent_is_turn_one() {
    assert_eq!(turn_number(IssueStatus::InProgress, 0, LIVE, OWED), Some(1));
    assert_eq!(turn_number(IssueStatus::Todo, 0, LIVE, NOT_OWED), Some(1));
}

#[test]
fn between_runs_it_is_the_next_turn() {
    assert_eq!(
        turn_number(IssueStatus::InProgress, 0, NO_RUN, OWED),
        Some(1)
    );
    assert_eq!(
        turn_number(IssueStatus::InProgress, 1, NO_RUN, OWED),
        Some(2)
    );
    assert_eq!(
        turn_number(IssueStatus::InProgress, 4, NO_RUN, OWED),
        Some(5)
    );
}

#[test]
fn no_run_and_nobody_owed_shows_no_line() {
    assert_eq!(
        turn_number(IssueStatus::InProgress, 0, NO_RUN, NOT_OWED),
        None
    );
    assert_eq!(
        turn_number(IssueStatus::InProgress, 3, NO_RUN, NOT_OWED),
        None
    );
}

#[test]
fn a_blocked_done_or_cancelled_task_shows_no_line() {
    for status in [
        IssueStatus::Blocked,
        IssueStatus::Done,
        IssueStatus::Cancelled,
    ] {
        for (used, live, owed) in [(0, LIVE, OWED), (2, NO_RUN, OWED), (3, LIVE, NOT_OWED)] {
            assert_eq!(turn_number(status, used, live, owed), None, "{status:?}");
        }
    }
}
