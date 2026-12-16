//! Which queued run goes first when runs compete for the machine. Queued
//! runs stand in one line: by piece of work (earliest milestone date, then
//! priority, then when the piece entered the line), and inside a piece by the
//! sub-task furthest along, then the earliest.

use chrono::{DateTime, NaiveDate, Utc};
use hulahoop_core::IssueStatus;
use uuid::Uuid;

/// Where a task stands, as far as the ranking looks.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    /// 0 in review, 1 in progress, 2 to do, 3 anything else.
    pub tier: u8,
    /// The target date of the piece's milestone: the parent's, for a
    /// sub-task.
    pub due: Option<NaiveDate>,
    /// 0 urgent, 1 high, 2 medium, 3 low, 4 unknown; the parent's, for a
    /// sub-task.
    pub priority: u8,
    /// When the run was queued.
    pub created_at: DateTime<Utc>,
    /// The task's key, for wait reasons.
    pub key: String,
    pub status: IssueStatus,
    /// The parent the task is a sub-task of, and its position there.
    pub part_of: Option<(Uuid, i64)>,
    /// The task is a sub-task and one of its family was worked on. Sent to
    /// the runner in the rank; the line itself does not read it.
    pub family_underway: bool,
    /// The piece of work: the parent's id for a sub-task, the task's own
    /// otherwise.
    pub piece: Uuid,
    /// When the piece entered the line. A task's later turns keep it, so
    /// the next agent's run stands where the task stood.
    pub entered_at: DateTime<Utc>,
}

impl Standing {
    /// The standing of a run of a task in `status`, with the piece's
    /// `priority`, `due` date, id and place in the line.
    pub fn new(
        status: IssueStatus,
        priority: &str,
        due: Option<NaiveDate>,
        created_at: DateTime<Utc>,
        key: String,
        piece: Uuid,
        entered_at: DateTime<Utc>,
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
            piece,
            entered_at,
        }
    }

    /// What the runner orders its live runs by: the piece's date, priority
    /// and place, then the tier.
    pub fn to_rank(&self) -> Rank {
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("a valid date");
        Rank {
            tier: self.tier,
            due_day: self
                .due
                .map(|due| due.signed_duration_since(epoch).num_days().max(0) as u32),
            priority: self.priority,
            family: u8::from(!self.family_underway),
            queued_at_ms: self.entered_at.timestamp_millis(),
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
    /// When the run's piece of work entered the line.
    pub queued_at_ms: i64,
}

/// `items` in the line's order, first first.
pub fn order<T>(mut items: Vec<(Standing, T)>) -> Vec<(Standing, T)> {
    items.sort_by_key(|(standing, _)| {
        (
            standing.due.is_none(),
            standing.due,
            standing.priority,
            standing.entered_at,
            standing.piece,
            standing.tier,
            standing.part_of.map(|(_, position)| position),
            standing.created_at,
        )
    });
    items
}

#[cfg(test)]
mod tests;
