//! A release's notes: derived from its tasks until a person edits them.

use super::DraftTask;

/// One line per task the notes do not leave out, in list order.
pub(super) fn prefill(tasks: &[DraftTask]) -> String {
    tasks
        .iter()
        .filter(|task| !task.left_out)
        .map(|task| match task.issue.pr_number {
            Some(number) => format!("- {} (#{number})", task.issue.title),
            None => format!("- {}", task.issue.title),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What to store after a save that gave `text`. Blank text brings the
/// prefill back, and so does text equal to the prefill or to the `shown`
/// notes: a sheet that sends back what it was shown must not freeze them.
pub(super) fn to_store(text: String, tasks: &[DraftTask], shown: &str) -> Option<String> {
    (!text.trim().is_empty() && text != prefill(tasks) && text != shown).then_some(text)
}
