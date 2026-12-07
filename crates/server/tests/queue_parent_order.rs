//! The queue order among sub-tasks (D12 of "Sub-tasks run in their order, and
//! a parent finishes when its last sub-task merges"): after the ranking, the
//! queued runs of one parent's sub-tasks keep the slots they hold and fill
//! them in position order. Runs of other tasks do not move.

use chrono::{Duration, Utc};
use hulahoop_core::IssueStatus;
use hulahoop_server::rank::{self, Standing};
use uuid::Uuid;

fn standing(key: &str, part_of: Option<(Uuid, i64)>) -> Standing {
    let mut standing = Standing::new(
        IssueStatus::Todo,
        "medium",
        None,
        Utc::now() - Duration::minutes(1),
        key.to_string(),
    );
    standing.part_of = part_of;
    standing
}

fn keys(items: Vec<(Standing, ())>) -> Vec<String> {
    rank::in_parent_order(items)
        .into_iter()
        .map(|(s, ())| s.key)
        .collect()
}

#[test]
fn siblings_fill_their_slots_in_the_parents_order_and_others_stay() {
    let (parent, other_parent) = (Uuid::now_v7(), Uuid::now_v7());
    let ranked = vec![
        (standing("LOOSE-1", None), ()),
        (standing("P-3", Some((parent, 3))), ()),
        (standing("Q-2", Some((other_parent, 2))), ()),
        (standing("LOOSE-2", None), ()),
        (standing("P-1", Some((parent, 1))), ()),
        (standing("Q-1", Some((other_parent, 1))), ()),
        (standing("P-2", Some((parent, 2))), ()),
    ];
    assert_eq!(
        keys(ranked),
        ["LOOSE-1", "P-1", "Q-1", "LOOSE-2", "P-2", "Q-2", "P-3"]
    );
}

#[test]
fn a_list_with_no_sub_task_keeps_the_ranked_order() {
    let ranked = vec![
        (standing("B", None), ()),
        (standing("A", None), ()),
        (standing("C", None), ()),
    ];
    assert_eq!(keys(ranked), ["B", "A", "C"]);
}
