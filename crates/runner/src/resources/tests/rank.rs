//! The rank a claim carries says whether the run's family is underway, and
//! the runner orders by it after the priority and before the age.

use crate::resources::{Need, Rank};
use serde_json::{json, Value};

fn rank(envelope: Value) -> Rank {
    Need::from_envelope(&json!({ "memoryBytes": 1, "rank": envelope })).rank
}

#[test]
fn an_underway_family_goes_before_an_older_run_of_the_same_priority() {
    let underway = rank(json!({ "tier": 2, "priority": 2, "family": 0, "queuedAtMs": 9000 }));
    let not_started = rank(json!({ "tier": 2, "priority": 2, "family": 1, "queuedAtMs": 1000 }));
    assert_eq!((underway.family, not_started.family), (0, 1));
    assert!(underway < not_started);
}

#[test]
fn a_higher_priority_still_goes_before_an_underway_family() {
    let underway = rank(json!({ "tier": 2, "priority": 3, "family": 0, "queuedAtMs": 1000 }));
    let higher = rank(json!({ "tier": 2, "priority": 2, "family": 1, "queuedAtMs": 9000 }));
    assert!(higher < underway);
}

#[test]
fn a_rank_from_an_older_server_has_no_family_underway() {
    let old = rank(json!({ "tier": 2, "priority": 2, "queuedAtMs": 1000 }));
    assert_eq!(old.family, 1);
    assert_eq!(Rank::UNRANKED.family, 0);
}
