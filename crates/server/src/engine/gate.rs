//! A blocked task: the answer to its question, and where the task resumes.

use super::*;
use crate::services::{CommentService, MemoryService};

impl Engine {
    pub async fn resume_issue(&self, issue_id: Uuid, answer: &str) -> Result<Issue> {
        self.resume_issue_as(issue_id, answer, None).await
    }

    /// [`Self::resume_issue`] on behalf of a person, who is named on the answer.
    pub async fn resume_issue_as(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = self.issue(issue_id).await?;
        if issue.status_enum() != IssueStatus::Blocked {
            bail!("the issue is {}, not blocked", issue.status_enum());
        }
        let pinned: Option<(String, String, Option<Uuid>)> = match issue.pinned_comment_id {
            Some(id) => CommentService::new(&self.db)
                .find(id)
                .await?
                .map(|comment| (comment.body, comment.author_type, comment.run_id)),
            None => None,
        };
        // Only an agent asks a question. What the server pins is its reason for
        // stopping the task, and a person can block a task with no word at all:
        // neither has anything to answer, so resuming needs no answer either.
        let asked = pinned
            .as_ref()
            .is_some_and(|(_, author, _)| author == "agent");
        let asking_run = pinned
            .as_ref()
            .and_then(|(_, _, run)| *run)
            .filter(|_| asked);
        let answer = answer.trim();
        if answer.is_empty() && asked {
            bail!("the agent asked a question; answer it to resume the task");
        }
        let question = pinned.map(|(body, _, _)| body).unwrap_or_default();
        // Where the answer sends the task is settled before anything is written:
        // an answer that cannot move the task must not leave a comment behind.
        let restored = hulahoop_core::resume_to(
            issue
                .status_before_blocked
                .as_deref()
                .and_then(IssueStatus::parse),
        )
        .ok_or_else(|| {
            anyhow!("this task has no status to return to; move it where it should go instead")
        })?;
        if answer.is_empty() {
            // Nothing was asked and nothing was said, so there is no pair for the
            // next turn to read. The pin goes now: left in place, the next run
            // would be handed the server's reason beside some older comment.
            sqlx::query("update issues set pinned_comment_id = null where id = ?")
                .bind(issue_id)
                .execute(&self.db.pool)
                .await?;
        } else {
            let body = if question.is_empty() {
                format!("Answer: {answer}")
            } else {
                format!("Answer to \"{question}\":\n\n{answer}")
            };
            let comment = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Human,
                    actor.map(|id| id.to_string()).as_deref(),
                    &body,
                    false,
                )
                .await?;
            if asked {
                // Saving a memory never blocks the answer: the task must move.
                if let Err(error) = MemoryService::new(&self.db)
                    .remember_answer(&issue, comment, &question, answer)
                    .await
                {
                    tracing::warn!(%issue_id, "saving the answer as a memory: {error:#}");
                }
            }
        }
        // The question stays pinned until a turn carries it: the pin is what puts
        // the pair in the next run's input, so it retires with the run that reads
        // it (`build_run_spec`), not with the answer that is only half of it.
        sqlx::query("update issues set status = ?, status_before_blocked = null, updated_at = ? where id = ?")
            .bind(restored.as_str())
            .bind(crate::db::now_rfc3339())
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        // An answer is a person's act, the same as a move: the status the task
        // returns to brings its own round of turns, so the queue belongs to that
        // status again.
        let _ = self.reset_turns(issue_id, restored).await;
        // The answer goes to whoever asked. The document's order would hand it
        // to the first name in the status, and when the reviewer asked that is
        // the developer: a turn with nothing to do, then a review from scratch.
        if let Some(run) = asking_run {
            if let Err(error) = self.asker_takes_the_next_turn(issue_id, run).await {
                tracing::warn!(%issue_id, "giving the answer to the agent that asked: {error:#}");
            }
        }
        let issue = self.issue(issue_id).await?;
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!("the answered turn could not start: {error}"),
                    false,
                )
                .await;
        }
        self.issue(issue_id).await
    }
}
