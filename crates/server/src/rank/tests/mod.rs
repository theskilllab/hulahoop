use super::*;
use chrono::Duration;

/// A run of task `key` queued `minutes` ago, alone in a piece that entered
/// the line `entered` minutes ago.
fn standing(
    key: &str,
    status: IssueStatus,
    priority: &str,
    due: Option<&str>,
    (entered, minutes): (i64, i64),
) -> Standing {
    let now = Utc::now();
    Standing::new(
        status,
        priority,
        due.map(|due| due.parse().unwrap()),
        now - Duration::minutes(minutes),
        key.to_string(),
        Uuid::now_v7(),
        now - Duration::minutes(entered),
    )
}

/// `standing` as the sub-task at `position` of the piece `parent`.
fn under(mut standing: Standing, parent: &Standing, position: i64) -> Standing {
    standing.piece = parent.piece;
    standing.entered_at = parent.entered_at;
    standing.part_of = Some((parent.piece, position));
    standing
}

fn keys(standings: Vec<Standing>) -> Vec<String> {
    let items = standings.into_iter().map(|s| (s, ())).collect();
    order(items).into_iter().map(|(s, ())| s.key).collect()
}

#[test]
fn an_earlier_milestone_date_goes_first_and_undated_last() {
    let order = keys(vec![
        standing("A", IssueStatus::InReview, "urgent", None, (9, 9)),
        standing("B", IssueStatus::Todo, "low", Some("2026-09-01"), (8, 8)),
        standing("C", IssueStatus::Todo, "low", Some("2026-03-01"), (1, 1)),
    ]);
    assert_eq!(order, ["C", "B", "A"]);
}

#[test]
fn priority_goes_before_the_place_in_the_line() {
    let order = keys(vec![
        standing("low", IssueStatus::InReview, "low", None, (9, 9)),
        standing("unknown", IssueStatus::InReview, "whatever", None, (10, 10)),
        standing("medium", IssueStatus::Todo, "medium", None, (8, 8)),
        standing("high", IssueStatus::Todo, "high", None, (7, 7)),
        standing("urgent", IssueStatus::Todo, "urgent", None, (1, 1)),
    ]);
    assert_eq!(order, ["urgent", "high", "medium", "low", "unknown"]);
}

/// The place decides, not the tier nor the run's own age: a task's next
/// turn, queued just now, keeps the task's place.
#[test]
fn the_piece_that_entered_first_goes_first_whatever_its_tier_or_run_age() {
    let order = keys(vec![
        standing("later", IssueStatus::InReview, "medium", None, (5, 50)),
        standing("first", IssueStatus::Todo, "medium", None, (30, 0)),
    ]);
    assert_eq!(order, ["first", "later"]);
}

#[test]
fn a_piece_keeps_its_runs_together_and_orders_them_by_tier_then_position() {
    let parent = standing("P", IssueStatus::InProgress, "medium", None, (30, 1));
    let other = standing("O", IssueStatus::InReview, "medium", None, (20, 40));
    let todo = under(
        standing("todo", IssueStatus::Todo, "medium", None, (0, 9)),
        &parent,
        0,
    );
    let second = under(
        standing("second", IssueStatus::InProgress, "medium", None, (0, 2)),
        &parent,
        2,
    );
    let first = under(
        standing("first", IssueStatus::InProgress, "medium", None, (0, 1)),
        &parent,
        1,
    );
    let review = under(
        standing("review", IssueStatus::InReview, "medium", None, (0, 0)),
        &parent,
        3,
    );
    let order = keys(vec![other, todo, second, first, review, parent]);
    assert_eq!(order, ["review", "P", "first", "second", "todo", "O"]);
}

#[test]
fn inside_one_task_the_older_run_goes_first() {
    let newer = standing("newer", IssueStatus::Todo, "medium", None, (10, 1));
    let mut older = standing("older", IssueStatus::Todo, "medium", None, (10, 5));
    older.piece = newer.piece;
    older.entered_at = newer.entered_at;
    assert_eq!(keys(vec![newer, older]), ["older", "newer"]);
}

#[test]
fn the_rank_sent_to_the_runner_is_a_frozen_key_with_the_place_in_the_line() {
    let reviewed = standing(
        "A",
        IssueStatus::InReview,
        "high",
        Some("1970-01-11"),
        (30, 5),
    );
    let rank = reviewed.to_rank();
    assert_eq!((rank.tier, rank.due_day, rank.priority), (0, Some(10), 1));
    assert_eq!(rank.queued_at_ms, reviewed.entered_at.timestamp_millis());
    let json =
        serde_json::to_value(standing("B", IssueStatus::Todo, "low", None, (5, 5)).to_rank())
            .unwrap();
    assert!(json.get("dueDay").is_none());
    assert_eq!(json["tier"], 2);
    assert_eq!(json["family"], 1, "no family underway");
    assert!(json["queuedAtMs"].is_i64());
}
