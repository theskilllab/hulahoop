//! Where a run stands in the line, from where its task stands: one rule for a
//! queued run and a run that waits for build room.

use crate::model::Run;
use crate::rank::Standing;
use crate::services::runs::QueuedTask;
use chrono::{DateTime, NaiveDate, Utc};
use hulahoop_core::IssueStatus;

/// The standing of `run`, whose task is `task`.
pub(super) fn standing_of(task: QueuedTask, run: &Run) -> Standing {
    let status = IssueStatus::parse(&task.status).unwrap_or(IssueStatus::Backlog);
    // A sub-task ranks by its parent's date and priority, the dials
    // a person turns to speed a family up or let it yield: its own
    // would split the piece.
    let due = if task.parent_id.is_some() {
        task.parent_target_date
    } else {
        task.target_date
    }
    .and_then(|due| NaiveDate::parse_from_str(&due, "%Y-%m-%d").ok());
    let priority = task.parent_priority.as_deref().unwrap_or(&task.priority);
    // A task linked under a parent while its run waited has no
    // place yet; the run's own time stands in.
    let entered_at = task
        .line_entered_at
        .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
        .map_or(run.created_at, |at| at.with_timezone(&Utc));
    let piece = task.parent_id.unwrap_or(run.issue_id);
    let mut standing = Standing::new(
        status,
        priority,
        due,
        run.created_at,
        task.issue_key,
        piece,
        entered_at,
    );
    standing.part_of = task.parent_id.zip(task.position);
    standing.family_underway = task.family_underway;
    standing
}
