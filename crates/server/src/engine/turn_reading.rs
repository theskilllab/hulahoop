//! What a decision model's reading of a closing message may do: send a turn
//! recorded as done to a person instead of the next agent, when the model is
//! sure the message says otherwise; and let a person pass such a turn on.
//!
//! The reading never moves a task forward and never touches a review, a
//! filed question or a turn that recorded nothing: those are read and stored
//! only.

use super::*;
use crate::db;
use crate::decision::{self, Reading};
use crate::decisions::{Decision, TurnReading};
use crate::model::Comment;
use crate::services::comments::NewComment;
use crate::services::{CommentService, DecisionService, IssueService, RunService};

/// The probability at or above which a reading sends a turn recorded as done
/// to a person. Lower than [`decision::THRESHOLD`] on purpose: a wrong stop
/// costs a person one glance, a wrong "done" costs the next agent a whole
/// turn spent on work that was not there.
pub const STOP_THRESHOLD: f64 = 0.7;

/// What [`Engine::pass_turn_as`] refuses with on a task a reading did not stop.
const NOT_WAITING: &str = "this task is not waiting on a reading of a turn";

/// The comment a pass writes, answering the stop.
const PASSED: &str = "Passed: the turn was finished.";

/// A stop shown on a task: which turn a reading stopped, and why.
#[derive(Debug, Clone, async_graphql::SimpleObject)]
pub struct StoppedTurn {
    /// The stopped run.
    pub run_id: Uuid,
    /// The name of the agent whose turn was stopped.
    pub agent: String,
    /// The decision model's short name: "Jev", "Clef".
    pub reader: String,
    /// How sure the model was of the reading that stopped the turn.
    pub probability: f64,
    /// The reading in words: "asking you something".
    pub read: String,
}

/// The reading that stops a turn: the decision that said so, how surely, and
/// what it read, in words.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stop {
    pub decision: Uuid,
    pub probability: f64,
    pub read: String,
}

/// What an answer reads as, in words a note can carry, when it is an answer
/// that stops a turn. `kind` is the decision's kind.
pub(crate) fn reading_words(kind: &str, answer: &str) -> Option<String> {
    let words = match (kind, answer) {
        ("turn_ending", "could_not_do") => "saying the work could not be done",
        ("turn_ending", "asking_a_person") => "asking you something",
        ("needs_person", "a_decision") => "needing a decision or an answer from you",
        ("needs_person", "a_secret") => "needing a secret, key or sign-in only you can give",
        ("needs_person", "access") => "needing access or a permission only you can grant",
        ("needs_person", "something_else") => "needing something only a person can supply",
        _ => return None,
    };
    Some(words.to_string())
}

/// Whether `reading` stops a turn recorded as done. The ending is weighed
/// first (could not do, then asking), then what a person must supply.
pub(crate) fn stop_for(reading: &TurnReading) -> Option<Stop> {
    let sure = |kind: &'static str| {
        move |(id, answer): &(Uuid, Reading)| {
            let read = reading_words(kind, &answer.answer)?;
            (answer.probability >= STOP_THRESHOLD).then_some(Stop {
                decision: *id,
                probability: answer.probability,
                read,
            })
        }
    };
    reading
        .ending
        .as_ref()
        .and_then(sure("turn_ending"))
        .or_else(|| reading.needs_person.as_ref().and_then(sure("needs_person")))
}

/// What a turn recorded itself, stored beside the model's reading of it: the
/// verdict as written, `question` when it filed one, `none` when it recorded
/// nothing.
pub(super) fn turn_marker(asked: bool, verdict: Option<&str>) -> &str {
    match verdict.map(str::trim) {
        _ if asked => "question",
        Some(verdict) if !verdict.is_empty() => verdict,
        _ => "none",
    }
}

/// The note pinned on a task a reading stopped.
fn stop_note(model: &str, agent: &str, stop: &Stop) -> String {
    format!(
        "{reader} read {agent}'s closing message as {read} ({p:.2}), though the turn was recorded as done, so the task waits for you instead of going to the next agent. The message is above. Answer here to give {agent} another turn with your answer, or pass the turn if it was finished.",
        reader = decision::short_name(model),
        read = stop.read,
        p = stop.probability,
    )
}

impl Engine {
    /// Sends a work turn recorded as done to a person when its reading is sure
    /// the closing message says otherwise. Returns whether it did; the caller
    /// hands the turn on when it did not.
    ///
    /// A turn answering an earlier stop is never stopped, so a wrong reading
    /// costs at most one stop per answer.
    pub(super) async fn stop_on_reading(
        &self,
        run: &Run,
        reading: Option<&TurnReading>,
    ) -> Result<bool> {
        let Some(reading) = reading else {
            return Ok(false);
        };
        let Some(stop) = stop_for(reading) else {
            return Ok(false);
        };
        if self.is_parent(run.issue_id).await? || self.answers_a_stop(run).await? {
            return Ok(false);
        }
        self.use_decision(stop.decision).await;
        let agent = self
            .author_name("agent", Some(&run.agent_id.to_string()))
            .await?;
        self.comment_on_run(
            run.issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &stop_note(&reading.model, &agent, &stop),
            true,
            Some(run.id),
        )
        .await?;
        self.transition(run.issue_id, IssueEvent::Blocked).await?;
        Ok(true)
    }

    /// Whether `run` is the turn a person's answer to a stop started.
    async fn answers_a_stop(&self, run: &Run) -> Result<bool> {
        let Some(parent) = run.parent_run_id else {
            return Ok(false);
        };
        Ok(DecisionService::new(&self.db)
            .stopped_turn(parent)
            .await?
            .is_some())
    }

    /// The stop a task waits on: Blocked, with the server's note pinned and
    /// tied to a succeeded run a reading stopped. `None` for any other task.
    async fn waiting_stop(&self, issue: &Issue) -> Result<Option<(Comment, Run, Decision)>> {
        if issue.status_enum() != IssueStatus::Blocked {
            return Ok(None);
        }
        let Some(pinned) = issue.pinned_comment_id else {
            return Ok(None);
        };
        let Some(note) = CommentService::new(&self.db).find(pinned).await? else {
            return Ok(None);
        };
        let Some(run_id) = note.run_id.filter(|_| note.author_type == "server") else {
            return Ok(None);
        };
        let Some(run) = RunService::new(&self.db).find(run_id).await? else {
            return Ok(None);
        };
        if run.status_enum() != RunStatus::Succeeded {
            return Ok(None);
        }
        let stopped = DecisionService::new(&self.db).stopped_turn(run_id).await?;
        Ok(stopped.map(|decision| (note, run, decision)))
    }

    /// The stop a task waits on, as the app shows it.
    pub async fn stopped_turn(&self, issue: &Issue) -> Result<Option<StoppedTurn>> {
        let Some((_, run, decision)) = self.waiting_stop(issue).await? else {
            return Ok(None);
        };
        let agent = self
            .author_name("agent", Some(&run.agent_id.to_string()))
            .await?;
        let read = decision
            .answer
            .as_deref()
            .and_then(|answer| reading_words(&decision.kind, answer))
            .unwrap_or_default();
        Ok(Some(StoppedTurn {
            run_id: run.id,
            agent,
            reader: decision::short_name(&decision.model).to_string(),
            probability: decision.probability.unwrap_or_default(),
            read,
        }))
    }

    /// A person says a stopped turn was finished: the task goes on as it would
    /// have had no reading stopped it. Refused on a task a reading did not
    /// stop.
    pub async fn pass_turn_as(&self, issue_id: Uuid, actor: Option<Uuid>) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let Some((note, run, _)) = self.waiting_stop(&issue).await? else {
            bail!(NOT_WAITING);
        };
        let restored = hulahoop_core::resume_to(
            issue
                .status_before_blocked
                .as_deref()
                .and_then(IssueStatus::parse),
        )
        .ok_or_else(|| {
            anyhow!("this task has no status to return to; move it where it should go instead")
        })?;
        let author_id = actor.map(|id| id.to_string());
        CommentService::new(&self.db)
            .add(NewComment {
                issue_id,
                author_type: hulahoop_core::AuthorType::Human.as_str(),
                author_id: author_id.as_deref(),
                body: PASSED,
                pinned: false,
                run_id: None,
                answers: Some(note.id),
            })
            .await?;
        IssueService::new(&self.db).unpin_comment(issue_id).await?;
        IssueService::new(&self.db)
            .set_status(issue_id, restored.as_str(), None, &db::now_rfc3339())
            .await?;
        self.follow_family(issue_id).await;
        self.advance_after_turn(issue_id, run.agent_id).await?;
        IssueService::new(&self.db).get(issue_id).await
    }
}

#[cfg(test)]
mod tests;
