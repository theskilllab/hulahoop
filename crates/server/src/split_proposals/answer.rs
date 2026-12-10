//! A person's typed answer to a split question. It is read for its meaning
//! by the decision model; only a sure "yes" files sub-tasks, a sure "no"
//! rejects, and anything else decides nothing and says so.

use crate::decision;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::split_proposals::SplitProposal;
use crate::services::{CommentService, RunService, SplitProposalService};
use anyhow::{anyhow, Result};
use hulahoop_core::{AuthorType, IssueStatus};
use uuid::Uuid;

/// Told once per proposal when the model read an answer but was not sure.
pub const UNSURE: &str = "I could not tell whether that accepts the split or rejects it, so nothing changed and the proposal is still open. Say \"accept\" or \"reject\", or say what should be different.";
/// Told once per proposal when nothing could read the answer.
pub const NOTHING_READS: &str = "Nothing reads typed answers here (no decision model is connected, or it did not answer), so nothing changed and the proposal is still open. Use Accept split or Reject on the task; Reject takes your reason.";
/// Told when a yes asks for a different split.
pub const READ_AS_CHANGED: &str = "Read as: split, but changed. The proposal was rejected with your answer as the reason, so the next plan can propose the changed split.";
/// The reason the planner reads when a person rejects without one.
pub const NO_REASON: &str = "Rejected, with no reason given.";

/// What a typed answer did to the split its question proposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAnswer {
    Accepted,
    Rejected,
    /// A yes that asks for something different: a rejection with that reason.
    RejectedWithChange,
    /// Read, but not clearly yes or no: nothing changed.
    Unclear,
    /// Nothing could read it: nothing changed.
    NotRead,
}

impl SplitAnswer {
    /// How a tool's result names it: `accepted`, `rejected` or `unclear`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Rejected | Self::RejectedWithChange => "rejected",
            Self::Unclear | Self::NotRead => "unclear",
        }
    }

    /// The sentence the person is told, when there is one.
    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::Accepted | Self::Rejected => None,
            Self::RejectedWithChange => Some(READ_AS_CHANGED),
            Self::Unclear => Some(UNSURE),
            Self::NotRead => Some(NOTHING_READS),
        }
    }
}

/// The two tool names, typed as a command: they are obeyed, not read.
pub(super) fn command(answer: &str) -> Option<SplitAnswer> {
    let bare = answer
        .trim()
        .trim_matches(|c: char| matches!(c, '`' | '"' | '\''))
        .trim();
    if bare.eq_ignore_ascii_case("accept_split") {
        Some(SplitAnswer::Accepted)
    } else if bare.eq_ignore_ascii_case("reject_split") {
        Some(SplitAnswer::Rejected)
    } else {
        None
    }
}

impl Engine {
    /// The open proposal the task waits on: blocked, with its question
    /// pinned. `None` for any other question.
    pub(crate) async fn split_waited_on(&self, issue: &Issue) -> Result<Option<SplitProposal>> {
        let open = SplitProposalService::new(&self.db)
            .open_of(issue.id)
            .await?;
        Ok(open.filter(|open| {
            issue.status_enum() == IssueStatus::Blocked
                && open.comment_id.is_some()
                && open.comment_id == issue.pinned_comment_id
        }))
    }

    /// Applies a typed answer to the split the task's question proposes:
    /// accepts, rejects (resuming the task with the answer as the reason) or
    /// keeps the text as a comment and changes nothing. `None` when the
    /// question is not an open split's, and the answer is an ordinary one.
    pub(crate) async fn answer_split(
        &self,
        issue: &Issue,
        answer: &str,
        by: Option<Uuid>,
    ) -> Result<Option<SplitAnswer>> {
        let Some(open) = self.split_waited_on(issue).await? else {
            return Ok(None);
        };
        let question = match open.comment_id {
            Some(id) => CommentService::new(&self.db).find(id).await?,
            None => None,
        };
        let question = question.map(|comment| comment.body).unwrap_or_default();
        let typed = command(answer);
        let read = match typed {
            Some(read) => read,
            None => self.read_split_answer(&open, &question, answer).await,
        };
        match read {
            SplitAnswer::Accepted => self.accept_by_answer(issue, &question, answer, by).await?,
            SplitAnswer::Rejected | SplitAnswer::RejectedWithChange => {
                let reason = if typed.is_some() { NO_REASON } else { answer };
                self.resume_answered(issue.id, reason, by).await?;
                if read == SplitAnswer::RejectedWithChange {
                    self.comment(issue.id, AuthorType::Server, None, READ_AS_CHANGED, false)
                        .await?;
                }
            }
            SplitAnswer::Unclear | SplitAnswer::NotRead => {
                self.keep_undecided(issue, &open, answer, by, read).await?
            }
        }
        Ok(Some(read))
    }

    /// Asks the decision model what the answer decides. The reading is
    /// stored on the proposing run and never marked used: a used decision
    /// labels how that run's turn ended.
    async fn read_split_answer(
        &self,
        proposal: &SplitProposal,
        question: &str,
        answer: &str,
    ) -> SplitAnswer {
        let run = match proposal.run_id {
            Some(id) => RunService::new(&self.db).find(id).await.ok().flatten(),
            None => None,
        };
        let Some(run) = run else {
            return SplitAnswer::NotRead;
        };
        let state = format!("{question}\n\nThe person's answer: {answer}");
        let Some(asked) = self
            .ask_decision_model(
                &run,
                "split_answer",
                &state,
                decision::split_answer_questions(),
            )
            .await
        else {
            return SplitAnswer::NotRead;
        };
        let reading = asked.answers.get("split_answer");
        let _ = self
            .store_decision(
                &run,
                "split_answer",
                reading,
                None,
                &asked.model,
                asked.latency_ms,
                asked.cost_usd,
                reading
                    .is_none()
                    .then_some("the model did not answer this question"),
            )
            .await;
        match reading {
            Some(reading) if reading.is("accept") => SplitAnswer::Accepted,
            Some(reading) if reading.is("accept_with_change") => SplitAnswer::RejectedWithChange,
            Some(reading) if reading.is("reject") => SplitAnswer::Rejected,
            _ => SplitAnswer::Unclear,
        }
    }

    /// Accepts first, so a refusal writes nothing; then the answer is written
    /// so the question shows answered, unless accepting answered it already
    /// for the planner to read. "Yes" is no decision worth recalling, so no
    /// memory is saved.
    async fn accept_by_answer(
        &self,
        issue: &Issue,
        question: &str,
        answer: &str,
        by: Option<Uuid>,
    ) -> Result<()> {
        let by = by.ok_or_else(|| anyhow!("sign in first"))?;
        if self.accept_split(issue.id, by).await?.answered {
            return Ok(());
        }
        self.write_answer(
            issue.id,
            question,
            answer,
            Some(by),
            issue.pinned_comment_id,
        )
        .await?;
        Ok(())
    }

    /// The answer stays as an ordinary comment, so the question stays open,
    /// and the person is told why the first time on this proposal.
    async fn keep_undecided(
        &self,
        issue: &Issue,
        proposal: &SplitProposal,
        answer: &str,
        by: Option<Uuid>,
        read: SplitAnswer,
    ) -> Result<()> {
        let author = by.map(|id| id.to_string());
        self.comment(
            issue.id,
            AuthorType::Human,
            author.as_deref(),
            answer,
            false,
        )
        .await?;
        let first = SplitProposalService::new(&self.db)
            .mark_unclear(proposal.id)
            .await?;
        if let (true, Some(note)) = (first, read.note()) {
            self.comment(issue.id, AuthorType::Server, None, note, false)
                .await?;
        }
        Ok(())
    }
}
