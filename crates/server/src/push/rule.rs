//! The Inbox rule, as the app's `inbox.ts` lists items: what about a task
//! waits for a person. Both sides are held to `fixtures/inbox-rule.json`.

use crate::parents::waits_on_sub_tasks;
use crate::services::issues::Waits;
use hulahoop_core::IssueStatus;
use serde::Serialize;
use uuid::Uuid;

/// Why an item reaches a person; the relay's own words for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Question,
    Ask,
    Stopped,
    Review,
    Done,
}

/// The id the app's Inbox knows an item by: a task's id, or `ask:<task id>`
/// for Lumi's question on it. Built only from an id, by the two constructors
/// below, so no text a person wrote can reach the relay through it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub(crate) struct Item(String);

impl Item {
    /// The task itself.
    pub(crate) fn task(id: Uuid) -> Self {
        Self(id.to_string())
    }

    /// Lumi's question on the task.
    pub(crate) fn ask(id: Uuid) -> Self {
        Self(format!("ask:{id}"))
    }
}

/// What about the task waits in the Inbox: nothing, one item, or the task and
/// Lumi's question on it.
pub(crate) fn waiting(task: &Waits) -> Vec<(Item, Kind)> {
    let mut items = Vec::new();
    if let Some(kind) = kind_of(task) {
        items.push((Item::task(task.id), kind));
    }
    if task.lumi_asks && !closed(&task.status) {
        items.push((Item::ask(task.id), Kind::Ask));
    }
    items
}

fn kind_of(task: &Waits) -> Option<Kind> {
    let status = IssueStatus::parse(&task.status)?;
    match status {
        // A parent has no pull request of its own; its sub-tasks in review are pushed themselves.
        IssueStatus::InReview if !task.is_parent => Some(Kind::Review),
        IssueStatus::Blocked
            if !waits_on_sub_tasks(status, task.left_a_status, task.pinned, task.is_parent) =>
        {
            match task.pinned_author.as_deref() {
                Some("agent") => Some(Kind::Question),
                _ => Some(Kind::Stopped),
            }
        }
        _ => None,
    }
}

fn closed(status: &str) -> bool {
    IssueStatus::parse(status).is_some_and(IssueStatus::is_terminal)
}
