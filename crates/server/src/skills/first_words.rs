//! The section a turn is given when a person's comment started it: the
//! comment, and the rule to open with a reply, which the task shows under
//! that comment.

use crate::engine::Engine;
use hulahoop_core::runspec::CommentInput;

/// The section's heading; the author and the quoted comment follow it.
pub const STARTED_BY_A_COMMENT: &str = "# This turn was started by a comment";

/// What the turn's first words are for.
pub const OPEN_WITH_A_REPLY: &str = "Open your turn with one or two sentences, before any tool call: what you took from this comment and what you will do first. They are shown on the task as your reply.";

impl Engine {
    /// `prompt` with the comment that started the turn and the opening rule
    /// appended; unchanged when no comment started it.
    pub(crate) fn told_what_started_it(
        prompt: String,
        started_by: Option<&CommentInput>,
    ) -> String {
        let Some(comment) = started_by else {
            return prompt;
        };
        let quoted: Vec<String> = comment
            .body
            .lines()
            .map(|line| format!("> {line}"))
            .collect();
        format!(
            "{prompt}\n\n{STARTED_BY_A_COMMENT}\n\n{} wrote:\n\n{}\n\n{OPEN_WITH_A_REPLY}\n",
            comment.author,
            quoted.join("\n")
        )
    }
}
