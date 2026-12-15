//! The message a writer job is given: the release, the ticked tasks by key
//! and title, and the previous release's notes for tone.

use crate::model::{Issue, Repo};

/// How many tasks the message lists by name.
const LISTED_TASKS: usize = 200;
/// What a listed title is cut to.
const TITLE_CHARS: usize = 200;
/// What the previous release's notes are cut to.
const PREVIOUS_CHARS: usize = 6_000;

/// What the writer is told about one release.
pub(crate) struct Brief<'a> {
    pub repo: &'a Repo,
    pub revision: &'a str,
    pub prerelease: bool,
    pub max_calls: i64,
    pub tasks: &'a [Issue],
    pub previous: Option<&'a str>,
}

/// The writer's message. No description is packed in: the writer reads each
/// task with its tools, within its limit on calls.
pub(crate) fn writer_message(brief: &Brief) -> String {
    let prerelease = if brief.prerelease { "yes" } else { "no" };
    let mut text = format!(
        "## The release\nRepository: {} (id {}). Commit: {}. Pre-release: {prerelease}.\nYou may make at most {} tool calls.\n\n## Tasks the notes are about\n",
        brief.repo.name, brief.repo.id, brief.revision, brief.max_calls
    );
    for task in brief.tasks.iter().take(LISTED_TASKS) {
        let title: String = task.title.chars().take(TITLE_CHARS).collect();
        text.push_str(&format!("- {}: {title}\n", task.issue_key));
    }
    let more = brief.tasks.len().saturating_sub(LISTED_TASKS);
    if more > 0 {
        text.push_str(&format!("and {more} more tasks not listed\n"));
    }
    if let Some(previous) = brief.previous.filter(|text| !text.trim().is_empty()) {
        let previous: String = previous.chars().take(PREVIOUS_CHARS).collect();
        text.push_str(&format!("\n## The previous release's notes\n{previous}\n"));
    }
    text.push_str("\nWrite the notes now. Answer with the notes only.");
    text
}
