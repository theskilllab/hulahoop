//! Checklists an agent ticks as it works: the items of a task's plan and of
//! its description. A tick is a turn result, like a verdict: it is recorded
//! when the agent calls `check_item` and written into the document when the
//! turn ends with a verdict, so a run that fails or is cancelled ticks nothing.
//!
//! An item is a Markdown task-list line (`- [ ] text`). It is found again by
//! its text, not its place, because a person may edit the document while the
//! agent works.

use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::issues::TextField;
use crate::services::{ArtifactService, IssueService, RunService};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

/// The documents that carry a checklist an agent may tick.
pub const LISTS: [&str; 2] = ["plan", "task"];

/// One item of a checklist. `number` counts from 1 in the order they appear.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub number: usize,
    pub text: String,
    pub done: bool,
}

/// A tick a turn recorded and has not yet applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Check {
    list: String,
    text: String,
    done: bool,
}

/// The parts of a task-list line: what comes before the box, whether it is
/// ticked, and the item's text. `None` for any other line.
fn task_line(line: &str) -> Option<(&str, bool, &str)> {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let marker = match rest.as_bytes().first()? {
        b'-' | b'*' | b'+' => 1,
        byte if byte.is_ascii_digit() => {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            match rest.as_bytes().get(digits)? {
                b'.' | b')' => digits + 1,
                _ => return None,
            }
        }
        _ => return None,
    };
    let after = rest[marker..].strip_prefix(' ')?;
    let done = match after.get(..3)? {
        "[ ]" => false,
        "[x]" | "[X]" => true,
        _ => return None,
    };
    let text = after[3..].strip_prefix(' ')?.trim();
    Some((&line[..indent + marker + 1], done, text))
}

/// Whether each line of `document` is inside a fenced code block, where a
/// line that looks like an item is an example, not an item.
fn fenced(document: &str) -> Vec<bool> {
    let mut inside = false;
    document
        .lines()
        .map(|line| {
            let fence =
                line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
            if fence {
                inside = !inside;
                return true;
            }
            inside
        })
        .collect()
}

/// The checklist items of a Markdown document, in order.
pub fn items(document: &str) -> Vec<Item> {
    let fenced = fenced(document);
    document
        .lines()
        .zip(fenced)
        .filter(|(_, fenced)| !fenced)
        .filter_map(|(line, _)| task_line(line))
        .enumerate()
        .map(|(index, (_, done, text))| Item {
            number: index + 1,
            text: text.to_string(),
            done,
        })
        .collect()
}

/// `document` with the first item of this text set to `done`, among the items
/// that are not already so. `None` when there is no such item.
fn ticked(document: &str, text: &str, done: bool) -> Option<String> {
    let fenced = fenced(document);
    let mut changed = false;
    let lines: Vec<String> = document
        .lines()
        .zip(fenced)
        .map(|(line, fenced)| match task_line(line) {
            Some((before, was, found)) if !fenced && !changed && was != done && found == text => {
                changed = true;
                format!("{before}[{}] {found}", if done { "x" } else { " " })
            }
            _ => line.to_string(),
        })
        .collect();
    changed.then(|| {
        let mut out = lines.join("\n");
        if document.ends_with('\n') {
            out.push('\n');
        }
        out
    })
}

impl Engine {
    /// The text that holds one of a task's checklists: its plan, or its
    /// description. Empty when the task has no plan.
    async fn checklist_document(&self, issue: &Issue, list: &str) -> Result<String> {
        match list {
            "task" => Ok(IssueService::new(&self.db).get(issue.id).await?.body),
            "plan" => Ok(ArtifactService::new(&self.db)
                .plan_of_issue(issue.id)
                .await?
                .map(|plan| plan.content)
                .unwrap_or_default()),
            other => bail!("a checklist is one of {}, not {other:?}", LISTS.join(", ")),
        }
    }

    /// The items of one of a task's checklists.
    pub async fn checklist(&self, issue: &Issue, list: &str) -> Result<Vec<Item>> {
        Ok(items(&self.checklist_document(issue, list).await?))
    }

    /// `check_item`: note that `run` ticks (or unticks) an item, to be applied
    /// when its turn ends. Returns the item as it will read.
    pub async fn record_check(
        &self,
        run: &Run,
        issue: &Issue,
        list: &str,
        number: i64,
        done: bool,
    ) -> Result<Item> {
        let listed = self.checklist(issue, list).await?;
        if listed.is_empty() {
            bail!("this task's {list} has no checklist items");
        }
        let found = usize::try_from(number)
            .ok()
            .and_then(|number| listed.iter().find(|item| item.number == number));
        let Some(item) = found else {
            bail!("the {list} has items 1 to {}, not {number}", listed.len());
        };
        let runs = RunService::new(&self.db);
        let mut checks = self.recorded_checks(run).await?;
        checks.retain(|check| !(check.list == list && check.text == item.text));
        checks.push(Check {
            list: list.to_string(),
            text: item.text.clone(),
            done,
        });
        runs.record_checks(run.id, &serde_json::to_string(&checks)?)
            .await?;
        Ok(Item {
            done,
            ..item.clone()
        })
    }

    async fn recorded_checks(&self, run: &Run) -> Result<Vec<Check>> {
        let recorded = RunService::new(&self.db)
            .turn_result(run.id)
            .await?
            .and_then(|result| result.checks);
        Ok(recorded
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }

    /// Write the ticks `run` recorded into the documents they belong to.
    /// Called when the turn ends with a verdict. An item whose text is no
    /// longer there is skipped: the document changed under the agent.
    pub(crate) async fn apply_checks(&self, issue: &Issue, run: &Run) -> Result<()> {
        let checks = self.recorded_checks(run).await?;
        for list in LISTS {
            let mine: Vec<&Check> = checks.iter().filter(|check| check.list == list).collect();
            if mine.is_empty() {
                continue;
            }
            let before = self.checklist_document(issue, list).await?;
            let mut document = before.clone();
            for check in mine {
                if let Some(next) = ticked(&document, &check.text, check.done) {
                    document = next;
                }
            }
            if document == before {
                continue;
            }
            match list {
                "task" => {
                    IssueService::new(&self.db)
                        .set_text(issue.id, TextField::Body, &document)
                        .await?;
                }
                _ => {
                    let artifacts = ArtifactService::new(&self.db);
                    if let Some(plan) = artifacts.plan_of_issue(issue.id).await? {
                        artifacts
                            .update(plan.id, None, None, Some(document))
                            .await?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
