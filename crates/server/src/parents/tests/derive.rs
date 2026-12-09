//! One case per row of the rule, and the readings the task settled.

use crate::parents::derive::{derive, Standing};
use hulahoop_core::IssueStatus;
use hulahoop_core::IssueStatus::{Backlog, Blocked, Cancelled, Done, InProgress, InReview, Todo};

fn idle(status: IssueStatus) -> Standing {
    Standing {
        status,
        worked: false,
    }
}

fn claimed(status: IssueStatus) -> Standing {
    Standing {
        status,
        worked: true,
    }
}

#[test]
fn no_sub_task_left_once_the_cancelled_are_put_aside_leaves_the_parent() {
    assert_eq!(derive(&[]), None);
    assert_eq!(derive(&[idle(Cancelled), idle(Cancelled)]), None);
}

#[test]
fn every_one_finished_with_one_done_is_done() {
    assert_eq!(derive(&[idle(Done), idle(Cancelled)]), Some(Done));
    assert_eq!(derive(&[idle(Done), claimed(Done)]), Some(Done));
}

#[test]
fn every_unfinished_one_blocked_is_blocked() {
    assert_eq!(
        derive(&[idle(Done), idle(Blocked), idle(Blocked)]),
        Some(Blocked)
    );
    assert_eq!(derive(&[idle(Blocked), idle(Cancelled)]), Some(Blocked));
}

#[test]
fn every_unfinished_one_in_review_is_in_review() {
    let three_done_one_in_review = [idle(Done), idle(Done), idle(Done), idle(InReview)];
    assert_eq!(derive(&three_done_one_in_review), Some(InReview));
}

#[test]
fn a_mix_of_begun_sub_tasks_is_in_progress() {
    assert_eq!(
        derive(&[idle(InReview), claimed(InProgress)]),
        Some(InProgress)
    );
    assert_eq!(derive(&[idle(Blocked), claimed(Todo)]), Some(InProgress));
    assert_eq!(derive(&[idle(Blocked), idle(InReview)]), Some(InProgress));
}

#[test]
fn some_done_and_the_rest_in_backlog_is_in_progress() {
    assert_eq!(derive(&[idle(Done), idle(Backlog)]), Some(InProgress));
}

#[test]
fn a_claimed_run_is_work_and_a_queued_one_is_not() {
    assert_eq!(derive(&[claimed(Todo), idle(Backlog)]), Some(InProgress));
    assert_eq!(derive(&[idle(Todo), idle(Backlog)]), Some(Todo));
}

#[test]
fn all_in_backlog_is_backlog() {
    assert_eq!(derive(&[idle(Backlog), idle(Backlog)]), Some(Backlog));
    assert_eq!(derive(&[idle(Backlog), idle(Cancelled)]), Some(Backlog));
}
