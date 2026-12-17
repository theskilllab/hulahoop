//! A comment sent with the resume action on a Blocked task: the comment is
//! stored, then the task resumes as the plain Resume would, so the agent that
//! starts reads it. Offered only where the plain Resume is.
//!
//! The steps run in this order so a refused action writes nothing, and a
//! resume that cannot start still keeps the comment: an error there would
//! make the app keep the draft and the person send it twice.

use super::*;
use crate::mentions::{Commenter, Mention};
use crate::services::{CommentService, IssueService};
use hulahoop_core::AuthorType;

/// What sending a comment with the resume action did.
pub struct CommentResumed {
    /// The comment stored.
    pub comment: Uuid,
    /// Whether the task left Blocked through Resume. It does not promise a
    /// run: a status a person owns, or a held task, starts none.
    pub resumed: bool,
    /// Why the task could not be resumed; none when it was.
    pub note: Option<String>,
}

impl Engine {
    /// Whether [`Self::comment_and_resume`] is offered on `issue`: where the
    /// plain Resume is.
    pub async fn resume_offered(&self, issue: &Issue) -> Result<bool> {
        Ok(self.resume_refusal(issue).await?.is_none())
    }

    /// Stores `body` as `by`'s comment, then resumes the task as Resume does
    /// and acts on the comment's mentions. Refused, writing nothing, when the
    /// body is blank or the plain Resume is not offered.
    pub(crate) async fn comment_and_resume(
        &self,
        issue_id: Uuid,
        by: Commenter,
        body: &str,
    ) -> Result<CommentResumed> {
        let body = body.trim();
        if body.is_empty() {
            bail!("a comment needs words");
        }
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if let Some(refusal) = self.resume_refusal(&issue).await? {
            bail!(refusal);
        }
        let stored = self.store_comment(&issue, &by, body, None).await?;
        let actor = match by {
            Commenter::Person(author) => author,
            Commenter::Lumi { acts_for } => Some(acts_for),
        };
        let note = match self.resume_issue_as(issue_id, "", actor).await {
            Ok(_) => None,
            Err(error) => Some(self.keep_unresumed(issue_id, &error).await?),
        };
        if let Err(error) = self
            .act_on_stored(issue_id, &by, body, &stored.mentions)
            .await
        {
            tracing::warn!(%issue_id, "acting on a resumed comment's mentions: {error:#}");
        }
        if matches!(by, Commenter::Person(_)) {
            self.started_by(issue_id, stored.id).await;
        }
        Ok(CommentResumed {
            comment: stored.id,
            resumed: note.is_none(),
            note,
        })
    }

    /// Why the plain Resume is not offered on `issue`, in words; none when
    /// it is.
    async fn resume_refusal(&self, issue: &Issue) -> Result<Option<String>> {
        let status = issue.status_enum();
        if status != IssueStatus::Blocked {
            return Ok(Some(format!(
                "{} is {}, not Blocked; comment on it instead",
                issue.issue_key,
                status.title()
            )));
        }
        if let Err(refused) = self.check_not_blocked_by_sub_tasks(issue).await {
            return Ok(Some(refused.to_string()));
        }
        if self.pinned_by_an_agent(issue).await? {
            return Ok(Some("answer the agent's question instead".into()));
        }
        if self.stopped_turn(issue).await?.is_some() {
            return Ok(Some(
                "this task waits on a reading of a turn; answer the agent or pass the turn instead"
                    .into(),
            ));
        }
        let before = issue
            .status_before_blocked
            .as_deref()
            .and_then(IssueStatus::parse);
        if hulahoop_core::resume_to(before).is_none() {
            return Ok(Some(
                "this task has no status to return to; move it where it should go instead".into(),
            ));
        }
        Ok(None)
    }

    async fn pinned_by_an_agent(&self, issue: &Issue) -> Result<bool> {
        let Some(pinned) = issue.pinned_comment_id else {
            return Ok(false);
        };
        let comment = CommentService::new(&self.db).find(pinned).await?;
        Ok(comment.is_some_and(|comment| comment.author_type == AuthorType::Agent.as_str()))
    }

    /// Writes why a resume after a stored comment failed, unpinned, and
    /// returns those words.
    async fn keep_unresumed(&self, issue_id: Uuid, error: &anyhow::Error) -> Result<String> {
        let note = format!("the comment was kept, but the task could not be resumed: {error}");
        self.comment(issue_id, AuthorType::Server, None, &note, false)
            .await?;
        Ok(note)
    }

    /// Acts on the mentions on the task as it is after the resume.
    async fn act_on_stored(
        &self,
        issue_id: Uuid,
        by: &Commenter,
        body: &str,
        mentions: &[Mention],
    ) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        self.act_on_mentions(&issue, by, body, mentions).await
    }
}
