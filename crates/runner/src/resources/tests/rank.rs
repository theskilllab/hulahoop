//! The rank a claim carries orders the live runs by the milestone date, the
//! priority and the piece of work's place in the line, then by the tier and
//! whether the run's family is underway.

use crate::resources::{Need, Rank};
use serde_json::{json, Value};

fn rank(envelope: Value) -> Rank {
    Need::from_envelope(&json!({ "memoryBytes": 1, "rank": envelope })).rank
}

#[test]
fn a_later_place_in_the_line_gives_way_before_a_worse_tier() {
    let first = rank(json!({ "tier": 2, "priority": 2, "family": 1, "queuedAtMs": 1000 }));
    let later = rank(json!({ "tier": 0, "priority": 2, "family": 0, "queuedAtMs": 9000 }));
    assert!(first < later);
}

#[test]
fn a_higher_priority_goes_before_an_earlier_place() {
    let earlier = rank(json!({ "tier": 0, "priority": 3, "family": 0, "queuedAtMs": 1000 }));
    let higher = rank(json!({ "tier": 2, "priority": 2, "family": 1, "queuedAtMs": 9000 }));
    assert!(higher < earlier);
}

#[test]
fn inside_one_place_the_tier_then_an_underway_family_go_first() {
    let review = rank(json!({ "tier": 0, "priority": 2, "family": 1, "queuedAtMs": 1000 }));
    let underway = rank(json!({ "tier": 2, "priority": 2, "family": 0, "queuedAtMs": 1000 }));
    let not_started = rank(json!({ "tier": 2, "priority": 2, "family": 1, "queuedAtMs": 1000 }));
    assert!(review < underway);
    assert!(underway < not_started);
}

#[test]
fn a_rank_from_an_older_server_has_no_family_underway() {
    let old = rank(json!({ "tier": 2, "priority": 2, "queuedAtMs": 1000 }));
    assert_eq!(old.family, 1);
    assert_eq!(Rank::UNRANKED.family, 0);
}
