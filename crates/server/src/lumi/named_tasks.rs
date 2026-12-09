//! The tasks a question to Lumi is about, sent to it in full.
//!
//! The workspace snapshot lists every task by key and title only: two hundred
//! descriptions would be most of the prompt on every question. So a question
//! about one task used to reach Lumi without that task's description, unless
//! it was asked in the task's own comments. A task the panel is open on, and
//! any task the question names by key, is now written out the same way.

use super::task_files::JobFiles;
use super::Engine;
use crate::model::Issue;
use crate::services::IssueService;
use crate::split_proposals::Entry;
use anyhow::Result;
use uuid::Uuid;

/// How many named tasks ride along in full. A question compares a few tasks,
/// not a backlog; past this the snapshot's one line per task has to do.
const TASKS_IN_FULL: usize = 5;
/// How many things that look like keys are looked up. A long paste can be
/// full of them (`utf-8`, `gpt-4`), and each one is a query.
const KEYS_TRIED: usize = 12;

/// What in `text` is written like a task key (`HUL-94`, `hul-94`), upper-cased,
/// in the order it appears and each once. Whether a task has that key is for
/// the caller to find out.
pub(super) fn task_keys(text: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        let Some((prefix, number)) = word.split_once('-') else {
            continue;
        };
        let lettered = (2..=10).contains(&prefix.len())
            && prefix.starts_with(|c: char| c.is_ascii_alphabetic())
            && prefix.chars().all(|c| c.is_ascii_alphanumeric());
        let numbered = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
        if lettered && numbered {
            let key = word.to_ascii_uppercase();
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

impl Engine {
    /// The question as Lumi is sent it: what the person is looking at, and
    /// the tasks it is about written out in full, with their files.
    pub(super) async fn lumi_message(
        &self,
        workspace_id: Uuid,
        text: &str,
        context: Option<&str>,
        issue_id: Option<Uuid>,
        files: &mut JobFiles,
    ) -> Result<String> {
        let mut message = match context {
            Some(context) => format!("Looking at: {context}\n\n{text}"),
            None => text.to_string(),
        };
        let named = self
            .lumi_named_tasks(workspace_id, context, text, issue_id, files)
            .await?;
        if !named.is_empty() {
            message = format!("{named}\n{message}");
        }
        if let Some(issue_id) = issue_id {
            let brief = self.lumi_task_brief(issue_id, files).await?;
            message = format!("{brief}\n\n{message}");
        }
        Ok(message)
    }

    /// The tasks a question is about, written out for Lumi: the one the panel
    /// is open on (`context`) first, then those the question names. Only tasks
    /// of this workspace are found. `already` is a task the caller sends
    /// itself, and is left out. Empty when the question names no task.
    pub(super) async fn lumi_named_tasks(
        &self,
        workspace_id: Uuid,
        context: Option<&str>,
        text: &str,
        already: Option<Uuid>,
        files: &mut JobFiles,
    ) -> Result<String> {
        let mut keys = task_keys(context.unwrap_or_default());
        for key in task_keys(text) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        let issues = IssueService::new(&self.db);
        let mut briefs = Vec::new();
        let mut left_out = Vec::new();
        for key in keys.into_iter().take(KEYS_TRIED) {
            let Some(issue) = issues.find_by_key(workspace_id, &key).await? else {
                continue;
            };
            if Some(issue.id) == already {
                continue;
            }
            if briefs.len() < TASKS_IN_FULL {
                briefs.push(self.lumi_task_brief(issue.id, files).await?);
            } else {
                left_out.push(key);
            }
        }
        let mut written = briefs.join("\n");
        if !left_out.is_empty() {
            written.push_str(&format!(
                "\nAlso named, but not written out here: {}. Say so if the answer needs them.\n",
                left_out.join(", ")
            ));
        }
        Ok(written)
    }

    /// A line for a written-out task that waits on a proposed split, so Lumi
    /// knows there is one to accept or reject. Empty otherwise.
    pub(super) async fn lumi_split_line(&self, issue: &Issue) -> Result<String> {
        let Some(open) = self.split_waited_on(issue).await? else {
            return Ok(String::new());
        };
        let entries: Vec<Entry> = serde_json::from_str(&open.entries)?;
        Ok(format!(
            "\nProposed split: waiting for a person to accept or reject it ({} sub-tasks).\n",
            entries.len()
        ))
    }
}
