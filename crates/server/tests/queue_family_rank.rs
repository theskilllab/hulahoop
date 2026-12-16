//! A family ranks as one piece of work: by its milestone date, its
//! priority and when it entered the line. Whether the family is underway
//! takes no part in the line; it is still sent to the runner in the rank.

use chrono::{DateTime, Duration, Utc};
use hulahoop_core::IssueStatus;
use hulahoop_server::rank::{self, Standing};
use uuid::Uuid;

struct Task<'a> {
    key: &'a str,
    priority: &'a str,
    entered_minutes_ago: i64,
    family: Option<(Uuid, bool)>,
}

fn standing(task: Task, now: DateTime<Utc>) -> Standing {
    let entered_at = now - Duration::minutes(task.entered_minutes_ago);
    let piece = task.family.map_or_else(Uuid::now_v7, |(parent, _)| parent);
    let mut standing = Standing::new(
        IssueStatus::Todo,
        task.priority,
        Some("2027-03-01".parse().unwrap()),
        now,
        task.key.to_string(),
        piece,
        entered_at,
    );
    if let Some((parent, underway)) = task.family {
        standing.part_of = Some((parent, 2));
        standing.family_underway = underway;
    }
    standing
}

fn keys(standings: Vec<Standing>) -> Vec<String> {
    let items = standings
        .into_iter()
        .map(|standing| (standing, ()))
        .collect();
    rank::order(items)
        .into_iter()
        .map(|(standing, ())| standing.key)
        .collect()
}

fn ranked(tasks: Vec<Task>) -> Vec<String> {
    let now = Utc::now();
    keys(tasks.into_iter().map(|task| standing(task, now)).collect())
}

fn loose<'a>(key: &'a str, priority: &'a str, entered_minutes_ago: i64) -> Task<'a> {
    Task {
        key,
        priority,
        entered_minutes_ago,
        family: None,
    }
}

fn sub_task<'a>(
    key: &'a str,
    priority: &'a str,
    entered_minutes_ago: i64,
    underway: bool,
) -> Task<'a> {
    Task {
        key,
        priority,
        entered_minutes_ago,
        family: Some((Uuid::now_v7(), underway)),
    }
}

/// An underway family does not pass a piece that entered the line before it.
#[test]
fn an_underway_family_waits_its_turn_behind_a_piece_that_entered_earlier() {
    let order = ranked(vec![
        sub_task("NEXT", "medium", 5, true),
        loose("EARLIER", "medium", 30),
    ]);
    assert_eq!(order, ["EARLIER", "NEXT"]);
}

#[test]
fn a_higher_priority_goes_before_a_family_that_entered_earlier() {
    let order = ranked(vec![
        sub_task("NEXT", "medium", 30, true),
        loose("HIGHER", "high", 5),
    ]);
    assert_eq!(order, ["HIGHER", "NEXT"]);
}

#[test]
fn an_earlier_milestone_date_goes_before_a_family_that_entered_earlier() {
    let now = Utc::now();
    let mut next = standing(sub_task("NEXT", "medium", 30, true), now);
    next.due = Some("2027-06-01".parse().unwrap());
    let earlier = standing(loose("EARLIER", "medium", 5), now);
    assert_eq!(keys(vec![next, earlier]), ["EARLIER", "NEXT"]);
}

/// The same key reaches the runner: 0 underway, 1 not, always sent.
#[test]
fn the_rank_sent_to_the_runner_carries_the_family_underway_flag() {
    let now = Utc::now();
    let underway = standing(sub_task("NEXT", "medium", 5, true), now).to_rank();
    let not_started = standing(sub_task("FIRST", "medium", 5, false), now).to_rank();
    let alone = standing(loose("LOOSE", "medium", 5), now).to_rank();
    assert_eq!(
        (underway.family, not_started.family, alone.family),
        (0, 1, 1)
    );
    let json = serde_json::to_value(alone).unwrap();
    assert_eq!(json["family"], 1);
}

/// `Standing::new` leaves the step off: the caller sets it, as `part_of`.
#[test]
fn a_new_standing_has_no_family_underway() {
    let now = Utc::now();
    let standing = Standing::new(
        IssueStatus::Todo,
        "medium",
        None,
        now,
        "T-1".to_string(),
        Uuid::now_v7(),
        now,
    );
    assert!(!standing.family_underway);
}
