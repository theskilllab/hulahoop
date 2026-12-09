//! The rule that turns where a parent's sub-tasks stand into its status. It
//! reads no database, so each row of the rule is tested on its own.

use hulahoop_core::IssueStatus;

/// One sub-task as the rule reads it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Standing {
    pub status: IssueStatus,
    /// A runner claimed one of its runs.
    pub worked: bool,
}

impl Standing {
    /// Whether work on the sub-task has begun: a claimed run, or a status
    /// only work reaches.
    fn begun(&self) -> bool {
        self.worked
            || matches!(
                self.status,
                IssueStatus::Done
                    | IssueStatus::InProgress
                    | IssueStatus::InReview
                    | IssueStatus::Blocked
            )
    }
}

/// The parent's status, first rule that fits; `None` when no sub-task is
/// left once the cancelled ones are put aside, and the parent stays where it
/// is. "Every" counts the sub-tasks that are not finished, so three done and
/// one in review is In review.
pub(crate) fn derive(subs: &[Standing]) -> Option<IssueStatus> {
    let counted: Vec<&Standing> = subs
        .iter()
        .filter(|sub| sub.status != IssueStatus::Cancelled)
        .collect();
    if counted.is_empty() {
        return None;
    }
    let unfinished: Vec<&&Standing> = counted
        .iter()
        .filter(|sub| sub.status != IssueStatus::Done)
        .collect();
    let every = |status: IssueStatus| unfinished.iter().all(|sub| sub.status == status);
    let status = if unfinished.is_empty() {
        IssueStatus::Done
    } else if every(IssueStatus::Blocked) {
        IssueStatus::Blocked
    } else if every(IssueStatus::InReview) {
        IssueStatus::InReview
    } else if counted.iter().any(|sub| sub.begun()) {
        IssueStatus::InProgress
    } else if counted.iter().any(|sub| sub.status == IssueStatus::Todo) {
        IssueStatus::Todo
    } else {
        IssueStatus::Backlog
    };
    Some(status)
}
