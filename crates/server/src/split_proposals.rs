//! A split into sub-tasks, proposed by the turn that writes a task's plan and
//! decided by a person.
//!
//! A turn records the split (`propose_split`, or `choose_repository` with
//! `others`); nothing exists yet. When the turn ends having left `plan.md`,
//! changed no files and judged nothing, the split becomes an open proposal,
//! pinned on the task as the agent's question, and the task is blocked. A
//! person accepts it (`accept_split`), which files the sub-tasks in order, or
//! answers the question, which rejects it and gives the planner the reason.
//!
//! The split is stored in one shape whichever tool recorded it, in
//! `run_turn_results.split` and, its entries only, in
//! `split_proposals.entries`.

mod accept;
mod hold;
mod record;
mod replan;

use crate::engine::Engine;
use crate::model::{Issue, Repo};
use crate::services::IssueLinkService;
use crate::splits::Merge;
use anyhow::{bail, Result};
use hulahoop_core::IssueStatus;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

pub use accept::AcceptedSplit;
pub(crate) use hold::Turn;
pub(crate) use record::ProposedEntry;

/// How many sub-tasks a proposal may leave a parent with: those it keeps
/// plus those proposed. A person approves the list in one read, each
/// sub-task costs a checkout, a pull request and several runs, and those in
/// one repository run one at a time; work wider than this is a milestone.
pub(crate) const SUB_TASKS_MAX: usize = 8;

/// A recorded split.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Proposed {
    /// The tool that recorded it: `propose_split` or `choose_repository`.
    pub from: String,
    pub reason: String,
    /// The sub-tasks in the order they start.
    pub entries: Vec<Entry>,
}

/// One proposed sub-task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub title: String,
    /// Its part of the plan; it becomes the sub-task's description.
    pub plan: String,
    pub repo_id: Option<Uuid>,
    #[serde(default)]
    pub after: Vec<After>,
    /// The sub-task once created, so a retried accept creates it once.
    #[serde(default)]
    pub task_id: Option<Uuid>,
}

/// What a proposed sub-task starts after, beyond the order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum After {
    /// An earlier entry of the same list, from 1.
    Position { position: usize },
    /// A sub-task of the parent that has started.
    Task { task: Uuid },
}

/// Another repository `choose_repository` listed, checked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Other {
    pub repo_id: Uuid,
    pub title: String,
    pub plan: String,
    pub merge: Merge,
}

/// The shape `choose_repository` stored before splits were proposals.
#[derive(Deserialize)]
struct OldSplit {
    others: Vec<Other>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Now(Proposed),
    Old(OldSplit),
}

/// The split of a repository choice: one sub-task per repository, in merge
/// order (those that merge before, the chosen repository's, those after),
/// each after the one before it. The chosen repository's carries no plan of
/// its own: the parent's goal and plan reach its runs as `part_of`.
pub(crate) fn from_choice(
    issue: &Issue,
    chosen: &Repo,
    reason: &str,
    others: Vec<Other>,
) -> Proposed {
    let (before, after): (Vec<Other>, Vec<Other>) = others
        .into_iter()
        .partition(|other| other.merge == Merge::Before);
    let own = Entry {
        title: format!("{} ({})", issue.title, chosen.name),
        plan: format!(
            "The part of {} that belongs in `{}`. The goal and the plan are the parent's; this run's input carries them as `part_of`.",
            issue.issue_key, chosen.name
        ),
        repo_id: Some(chosen.id),
        after: vec![],
        task_id: None,
    };
    let as_entry = |other: Other| Entry {
        title: other.title,
        plan: other.plan,
        repo_id: Some(other.repo_id),
        after: vec![],
        task_id: None,
    };
    let mut entries: Vec<Entry> = before.into_iter().map(as_entry).collect();
    entries.push(own);
    entries.extend(after.into_iter().map(as_entry));
    for (index, entry) in entries.iter_mut().enumerate().skip(1) {
        entry.after = vec![After::Position { position: index }];
    }
    Proposed {
        from: "choose_repository".into(),
        reason: reason.to_string(),
        entries,
    }
}

/// A split as `run_turn_results.split` holds it, in either shape. The old
/// one needs the repository the turn chose and its reason.
pub(crate) fn decode(raw: &str, issue: &Issue, chosen: Option<(&Repo, &str)>) -> Result<Proposed> {
    match serde_json::from_str::<Stored>(raw)? {
        Stored::Now(proposed) => Ok(proposed),
        Stored::Old(old) => {
            let Some((repo, reason)) = chosen else {
                bail!("a split by repository without the repository chosen");
            };
            Ok(from_choice(issue, repo, reason, old.others))
        }
    }
}

/// The sub-tasks a parent keeps and those a new split replaces.
pub(crate) struct Standing {
    /// Not cancelled, and started or finished: never touched by a split.
    pub kept: Vec<Issue>,
    /// Never started and not finished: replaced by an accepted split.
    pub replaced: Vec<Issue>,
}

impl Standing {
    pub(crate) fn is_empty(&self) -> bool {
        self.kept.is_empty() && self.replaced.is_empty()
    }
}

/// The question a person answers: the sub-tasks in order, why, what is kept
/// and replaced, and how to accept or reject.
pub(crate) fn question(
    key: &str,
    proposed: &Proposed,
    repo_names: &HashMap<Uuid, String>,
    task_keys: &HashMap<Uuid, String>,
    standing: &Standing,
) -> String {
    let lines: Vec<String> = proposed
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| entry_line(index + 1, entry, repo_names, task_keys))
        .collect();
    let mut text = format!(
        "I propose splitting this task into {} sub-tasks, started in this order:\n\n{}\n\nWhy: {}\n\n",
        proposed.entries.len(),
        lines.join("\n"),
        proposed.reason
    );
    if !standing.is_empty() {
        text.push_str(&standing_line(standing));
        text.push_str("\n\n");
    }
    text.push_str(&format!(
        "Accept it with `accept_split` (ask Lumi to accept the split on {key}). Answering this question rejects the split: your answer is the reason the next planning turn reads."
    ));
    text
}

fn entry_line(
    position: usize,
    entry: &Entry,
    repo_names: &HashMap<Uuid, String>,
    task_keys: &HashMap<Uuid, String>,
) -> String {
    let mut line = format!("{position}. **{}**", entry.title);
    if let Some(name) = entry.repo_id.and_then(|id| repo_names.get(&id)) {
        line.push_str(&format!(" · `{name}`"));
    }
    if !entry.after.is_empty() {
        let after: Vec<String> = entry
            .after
            .iter()
            .map(|after| match after {
                After::Position { position } => position.to_string(),
                After::Task { task } => task_keys.get(task).cloned().unwrap_or_default(),
            })
            .collect();
        line.push_str(&format!(" · after {}", after.join(", ")));
    }
    line
}

/// `Keeps: SHP-4 (in progress). Replaces: SHP-5, SHP-6 (not started).`
fn standing_line(standing: &Standing) -> String {
    let kept: Vec<String> = standing
        .kept
        .iter()
        .map(|issue| {
            let status = IssueStatus::parse(&issue.status)
                .map(|status| status.title().to_lowercase())
                .unwrap_or_else(|| issue.status.clone());
            format!("{} ({status})", issue.issue_key)
        })
        .collect();
    let replaced: Vec<&str> = standing
        .replaced
        .iter()
        .map(|issue| issue.issue_key.as_str())
        .collect();
    let kept = if kept.is_empty() {
        "nothing".to_string()
    } else {
        kept.join(", ")
    };
    let replaced = if replaced.is_empty() {
        "nothing".to_string()
    } else {
        format!("{} (not started)", replaced.join(", "))
    };
    format!("Keeps: {kept}. Replaces: {replaced}.")
}

impl Engine {
    /// The parent's sub-tasks, sorted into those a split keeps and those it
    /// replaces, each in order.
    pub(crate) async fn standing_of(&self, parent: Uuid) -> Result<Standing> {
        let links = IssueLinkService::new(&self.db);
        let unstarted = links.unstarted_sub_tasks(parent).await?;
        let mut standing = Standing {
            kept: vec![],
            replaced: vec![],
        };
        for (_, sub) in links.sub_tasks_of(&[parent]).await? {
            if unstarted.contains(&sub.id) {
                standing.replaced.push(sub);
            } else if sub.status != IssueStatus::Cancelled.as_str() {
                standing.kept.push(sub);
            }
        }
        Ok(standing)
    }
}

#[cfg(test)]
mod tests;
