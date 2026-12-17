//! A turn a person's comment started opens with the agent's first words,
//! shown on the task as a reply to that comment while the run still runs.
//! The run is stamped with the comment when it is dispatched; the runner
//! sends the first text it kept, and the server stores it as written.

use super::{Engine, SUMMARY_CHARS};
use crate::services::comments::NewComment;
use crate::services::{CommentService, RunService};
use anyhow::Result;
use hulahoop_core::AuthorType;
use serde_json::Value;
use uuid::Uuid;

impl Engine {
    /// Stamp the task's live run with the person's comment that started it.
    /// A run older than the comment was already live, so the comment did not
    /// start it and it is left alone. Never fails the comment: an error is
    /// only logged.
    pub(crate) async fn started_by(&self, issue_id: Uuid, comment_id: Uuid) {
        if let Err(error) = self.stamp_live_run(issue_id, comment_id).await {
            tracing::warn!(%issue_id, %comment_id, "stamping the run a comment started: {error:#}");
        }
    }

    async fn stamp_live_run(&self, issue_id: Uuid, comment_id: Uuid) -> Result<()> {
        let runs = RunService::new(&self.db);
        let Some(run) = runs.live_on(issue_id).await? else {
            return Ok(());
        };
        let Some(comment) = CommentService::new(&self.db).find(comment_id).await? else {
            return Ok(());
        };
        if run.reply_to_comment_id.is_some() || run.created_at < comment.created_at {
            return Ok(());
        }
        runs.set_reply_to(run.id, comment_id).await?;
        Ok(())
    }

    /// A `first_words` event: the agent's first text of a stamped run becomes
    /// its reply to the stamped comment, once. Any other run's event adds
    /// nothing.
    pub(super) async fn first_words_said(&self, run_id: Uuid, payload: &Value) -> Result<()> {
        let Some(run) = RunService::new(&self.db).find(run_id).await? else {
            return Ok(());
        };
        let Some(comment) = run.reply_to_comment_id else {
            return Ok(());
        };
        let comments = CommentService::new(&self.db);
        if comments.reply_of_run(run_id).await?.is_some() {
            return Ok(());
        }
        let text = payload["text"].as_str().unwrap_or_default().trim();
        if text.is_empty() {
            return Ok(());
        }
        let body: String = text.chars().take(SUMMARY_CHARS).collect();
        let author_id = run.agent_id.to_string();
        comments
            .add(NewComment {
                issue_id: run.issue_id,
                author_type: AuthorType::Agent.as_str(),
                author_id: Some(&author_id),
                body: &body,
                pinned: false,
                run_id: Some(run_id),
                answers: None,
                replies: Some(comment),
            })
            .await?;
        Ok(())
    }
}
