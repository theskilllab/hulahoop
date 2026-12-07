//! The title and description a task's pull request is opened or updated with.
//! What an agent gave is used exactly; otherwise the task's title, and the
//! run's summary followed by the reviewer's verdict. Neither names Hulahoop.

use crate::db;
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::ReviewService;
use anyhow::Result;

/// What a default description is made of, or the one an agent gave.
struct Parts<'a> {
    given: Option<&'a str>,
    /// For whoever merges a split task: which pull request goes first.
    note: Option<&'a str>,
    summary: Option<&'a str>,
    review: Option<&'a str>,
}

impl Engine {
    /// The final title and description of `issue`'s pull request for `run`'s
    /// head, as the runner sends them to GitHub.
    pub(crate) async fn pull_request_text(
        &self,
        issue: &Issue,
        run: Option<&Run>,
    ) -> Result<(String, String)> {
        let review = match run {
            Some(run) => {
                ReviewService::new(&self.db)
                    .latest_body_of_run(run.id)
                    .await?
            }
            None => None,
        };
        let note = self.merge_order_note(issue.id).await?;
        let body = description(Parts {
            given: issue.pr_description.as_deref(),
            note: note.as_deref(),
            summary: run.and_then(|run| run.summary.as_deref()),
            review: review.as_deref(),
        });
        Ok((title(issue), body))
    }
}

impl Issue {
    /// A fingerprint of the pull request text an agent gave, `None` when it
    /// gave none. A push records it, so new text alone updates the pull
    /// request.
    pub(crate) fn given_text_pin(&self) -> Option<String> {
        if self.pr_title.is_none() && self.pr_description.is_none() {
            return None;
        }
        let title = self.pr_title.as_deref().unwrap_or("");
        let description = self.pr_description.as_deref().unwrap_or("");
        Some(db::sha256_hex(
            format!("{title}\u{0}{description}").as_bytes(),
        ))
    }
}

fn title(issue: &Issue) -> String {
    issue
        .pr_title
        .clone()
        .unwrap_or_else(|| issue.title.clone())
}

fn description(parts: Parts) -> String {
    if let Some(given) = parts.given {
        return given.to_string();
    }
    let mut body = String::new();
    if let Some(note) = parts.note {
        body.push_str(&format!("{note}\n---\n\n"));
    }
    let summary = parts.summary.unwrap_or("").trim();
    if summary.is_empty() {
        body.push_str("The agent left no summary for this change.\n");
    } else {
        body.push_str(&format!("{summary}\n"));
    }
    let review = parts.review.unwrap_or("").trim();
    if !review.is_empty() {
        body.push_str(&format!("\n**Reviewer verdict**\n\n{review}\n"));
    }
    body
}
