//! Which queued run goes first when runs compete for the machine: the task
//! closest to done, then the earliest milestone date, then the priority (a
//! sub-task's is its parent's), then a task whose family is underway, then
//! the oldest run. A run that has waited too long goes before all of those, so
//! low-ranked work is never starved.

use chrono::{DateTime, NaiveDate, Utc};
use hulahoop_core::IssueStatus;
use std::collections::HashMap;
use uuid::Uuid;

/// Where a task stands, as far as the ranking looks.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    /// 0 in review, 1 in progress, 2 to do, 3 anything else.
    pub tier: u8,
    /// The target date of the task's milestone.
    pub due: Option<NaiveDate>,
    /// 0 urgent, 1 high, 2 medium, 3 low, 4 unknown.
    pub priority: u8,
    pub created_at: DateTime<Utc>,
    /// The task's key, for wait reasons.
    pub key: String,
    pub status: IssueStatus,
    /// The parent the task is a sub-task of, and its position there.
    pub part_of: Option<(Uuid, i64)>,
    /// The task is a sub-task and one of its family was worked on: it goes
    /// before others of the same priority, so a started family is finished.
    pub family_underway: bool,
}

impl Standing {
    pub fn new(
        status: IssueStatus,
        priority: &str,
        due: Option<NaiveDate>,
        created_at: DateTime<Utc>,
        key: String,
    ) -> Standing {
        let tier = match status {
            IssueStatus::InReview => 0,
            IssueStatus::InProgress => 1,
            IssueStatus::Todo => 2,
            _ => 3,
        };
        let priority = match priority {
            "urgent" => 0,
            "high" => 1,
            "medium" => 2,
            "low" => 3,
            _ => 4,
        };
        Standing {
            tier,
            due,
            priority,
            created_at,
            key,
            status,
            part_of: None,
            family_underway: false,
        }
    }

    /// The task was started: work on it is further along than a To do task.
    pub fn is_underway(&self) -> bool {
        self.tier <= 1
    }

    /// What the runner orders its live runs by. Ageing is left out: a live
    /// run is not waiting any more.
    pub fn to_rank(&self) -> Rank {
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("a valid date");
        Rank {
            tier: self.tier,
            due_day: self
                .due
                .map(|due| due.signed_duration_since(epoch).num_days().max(0) as u32),
            priority: self.priority,
            family: u8::from(!self.family_underway),
            queued_at_ms: self.created_at.timestamp_millis(),
        }
    }
}

/// A run's rank on the wire; lower is better, `due_day` none is last.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rank {
    pub tier: u8,
    /// Days since 1970-01-01.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_day: Option<u32>,
    pub priority: u8,
    /// 0 when the task's family is underway, 1 when not.
    pub family: u8,
    pub queued_at_ms: i64,
}

/// `items` best first. A run that has waited longer than `ageing_secs` goes
/// before all others, the longest waiting first.
pub fn order<T>(
    mut items: Vec<(Standing, T)>,
    now: DateTime<Utc>,
    ageing_secs: i64,
) -> Vec<(Standing, T)> {
    items.sort_by_key(|(standing, _)| {
        let aged = (now - standing.created_at).num_seconds() > ageing_secs;
        if aged {
            (false, 0, true, None, 0, false, standing.created_at)
        } else {
            (
                true,
                standing.tier,
                standing.due.is_none(),
                standing.due,
                standing.priority,
                !standing.family_underway,
                standing.created_at,
            )
        }
    });
    items
}

/// `items`, ranked, with the sub-tasks of each parent put in the parent's
/// order: they keep the slots the ranking gave them and fill them by
/// position. The order only means something among siblings, so every other
/// item stays where it is.
pub fn in_parent_order<T>(items: Vec<(Standing, T)>) -> Vec<(Standing, T)> {
    let mut slots: HashMap<Uuid, Vec<usize>> = HashMap::new();
    for (index, (standing, _)) in items.iter().enumerate() {
        if let Some((parent, _)) = standing.part_of {
            slots.entry(parent).or_default().push(index);
        }
    }
    let mut placed: Vec<Option<(Standing, T)>> = items.into_iter().map(Some).collect();
    for indexes in slots.into_values() {
        let mut siblings: Vec<(Standing, T)> = indexes
            .iter()
            .filter_map(|&index| placed[index].take())
            .collect();
        siblings.sort_by_key(|(standing, _)| standing.part_of.map(|(_, position)| position));
        for (index, sibling) in indexes.into_iter().zip(siblings) {
            placed[index] = Some(sibling);
        }
    }
    placed.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    const AGEING: i64 = 3600;

    fn standing(status: IssueStatus, priority: &str, due: Option<&str>, minutes: i64) -> Standing {
        Standing::new(
            status,
            priority,
            due.map(|due| due.parse().unwrap()),
            Utc::now() - Duration::minutes(minutes),
            format!("T-{minutes}"),
        )
    }

    fn keys(standings: Vec<Standing>) -> Vec<String> {
        let items = standings.into_iter().map(|s| (s, ())).collect();
        order(items, Utc::now(), AGEING)
            .into_iter()
            .map(|(s, ())| s.key)
            .collect()
    }

    #[test]
    fn closer_to_done_goes_first() {
        let order = keys(vec![
            standing(IssueStatus::Blocked, "urgent", None, 4),
            standing(IssueStatus::Todo, "urgent", None, 3),
            standing(IssueStatus::InProgress, "low", None, 2),
            standing(IssueStatus::InReview, "low", None, 1),
        ]);
        assert_eq!(order, ["T-1", "T-2", "T-3", "T-4"]);
    }

    #[test]
    fn an_earlier_milestone_date_goes_first_and_undated_last() {
        let order = keys(vec![
            standing(IssueStatus::Todo, "urgent", None, 4),
            standing(IssueStatus::Todo, "low", Some("2026-09-01"), 3),
            standing(IssueStatus::Todo, "low", Some("2026-03-01"), 2),
        ]);
        assert_eq!(order, ["T-2", "T-3", "T-4"]);
    }

    #[test]
    fn priority_breaks_a_tie_and_then_the_older_run_goes_first() {
        let order = keys(vec![
            standing(IssueStatus::Todo, "low", None, 9),
            standing(IssueStatus::Todo, "medium", None, 8),
            standing(IssueStatus::Todo, "high", None, 7),
            standing(IssueStatus::Todo, "urgent", None, 5),
            standing(IssueStatus::Todo, "urgent", None, 6),
            standing(IssueStatus::Todo, "whatever", None, 10),
        ]);
        assert_eq!(order, ["T-6", "T-5", "T-7", "T-8", "T-9", "T-10"]);
    }

    #[test]
    fn an_aged_run_goes_before_the_rest_and_aged_runs_by_age() {
        let order = keys(vec![
            standing(IssueStatus::InReview, "urgent", Some("2026-01-01"), 5),
            standing(IssueStatus::Todo, "low", None, 61),
            standing(IssueStatus::Backlog, "low", None, 90),
            standing(IssueStatus::Todo, "low", None, 59),
        ]);
        assert_eq!(order, ["T-90", "T-61", "T-5", "T-59"]);
    }

    #[test]
    fn the_rank_sent_to_the_runner_is_a_frozen_key() {
        let rank = standing(IssueStatus::InReview, "high", Some("1970-01-11"), 5).to_rank();
        assert_eq!((rank.tier, rank.due_day, rank.priority), (0, Some(10), 1));
        let json =
            serde_json::to_value(standing(IssueStatus::Todo, "low", None, 5).to_rank()).unwrap();
        assert!(json.get("dueDay").is_none());
        assert_eq!(json["tier"], 2);
        assert_eq!(json["family"], 1, "no family underway");
    }
}
