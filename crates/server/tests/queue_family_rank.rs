//! A started family goes first within a priority: after the tier, the
//! milestone date and the priority, a task whose family is underway goes
//! before one whose family is not, and only then the older run. Ageing still
//! goes before everything.

use chrono::{DateTime, Duration, Utc};
use hulahoop_core::IssueStatus;
use hulahoop_server::rank::{self, Standing};
use uuid::Uuid;

const AGEING: i64 = 3600;

struct Task<'a> {
    key: &'a str,
    priority: &'a str,
    minutes_ago: i64,
    family: Option<(Uuid, bool)>,
}

fn standing(task: Task, now: DateTime<Utc>) -> Standing {
    let mut standing = Standing::new(
        IssueStatus::Todo,
        task.priority,
        Some("2027-03-01".parse().unwrap()),
        now - Duration::minutes(task.minutes_ago),
        task.key.to_string(),
    );
    if let Some((parent, underway)) = task.family {
        standing.part_of = Some((parent, 2));
        standing.family_underway = underway;
    }
    standing
}

fn keys(tasks: Vec<Task>) -> Vec<String> {
    let now = Utc::now();
    let items = tasks
        .into_iter()
        .map(|task| (standing(task, now), ()))
        .collect();
    rank::order(items, now, AGEING)
        .into_iter()
        .map(|(standing, ())| standing.key)
        .collect()
}

fn loose<'a>(key: &'a str, priority: &'a str, minutes_ago: i64) -> Task<'a> {
    Task {
        key,
        priority,
        minutes_ago,
        family: None,
    }
}

fn sub_task<'a>(key: &'a str, priority: &'a str, minutes_ago: i64, underway: bool) -> Task<'a> {
    Task {
        key,
        priority,
        minutes_ago,
        family: Some((Uuid::now_v7(), underway)),
    }
}

/// Done when 2.
#[test]
fn an_underway_familys_next_sub_task_goes_before_an_older_task_of_the_same_priority() {
    let order = keys(vec![
        loose("OLDER", "medium", 30),
        sub_task("NEXT", "medium", 5, true),
    ]);
    assert_eq!(order, ["NEXT", "OLDER"]);
}

/// Done when 3.
#[test]
fn an_underway_familys_next_sub_task_goes_after_a_task_of_higher_priority() {
    let order = keys(vec![
        sub_task("NEXT", "medium", 30, true),
        loose("HIGHER", "high", 5),
    ]);
    assert_eq!(order, ["HIGHER", "NEXT"]);
}

/// Done when 4: a family where nothing has started gets nothing from the
/// step, so age alone decides, both ways round.
#[test]
fn a_family_that_has_not_started_ranks_as_an_unrelated_task() {
    assert_eq!(
        keys(vec![
            sub_task("FIRST", "medium", 5, false),
            loose("OLDER", "medium", 30),
        ]),
        ["OLDER", "FIRST"]
    );
    assert_eq!(
        keys(vec![
            loose("NEWER", "medium", 5),
            sub_task("FIRST", "medium", 30, false),
        ]),
        ["FIRST", "NEWER"]
    );
}

/// Done when 5.
#[test]
fn an_aged_run_goes_before_an_underway_familys_next_sub_task() {
    let order = keys(vec![
        sub_task("NEXT", "urgent", 5, true),
        loose("AGED", "low", 61),
    ]);
    assert_eq!(order, ["AGED", "NEXT"]);
}

/// The step sits after priority and the date, never before them.
#[test]
fn an_earlier_milestone_date_still_goes_before_an_underway_family() {
    let now = Utc::now();
    let mut next = standing(sub_task("NEXT", "medium", 30, true), now);
    next.due = Some("2027-06-01".parse().unwrap());
    let earlier = standing(loose("EARLIER", "medium", 5), now);
    let order: Vec<String> = rank::order(vec![(next, ()), (earlier, ())], now, AGEING)
        .into_iter()
        .map(|(standing, ())| standing.key)
        .collect();
    assert_eq!(order, ["EARLIER", "NEXT"]);
}

/// The same key reaches the runner: 0 underway, 1 not, always sent.
#[test]
fn the_rank_sent_to_the_runner_says_whether_the_family_is_underway() {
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
    let standing = Standing::new(
        IssueStatus::Todo,
        "medium",
        None,
        Utc::now(),
        "T-1".to_string(),
    );
    assert!(!standing.family_underway);
}
