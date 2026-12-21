//! What a decision model's reading of a closing message may do: send a turn
//! recorded as done to a person instead of the next agent, when the model is
//! sure the message says otherwise; and let a person pass such a turn on.
//!
//! The reading never moves a task forward and never touches a review, a
//! filed question or a turn that recorded nothing: those are read and stored
//! only.

use super::*;
use crate::db;
use crate::decision;
use crate::decision::TurnFacts;
use crate::decisions::{Decision, TurnReading};
use crate::model::Comment;
use crate::services::comments::NewComment;
use crate::services::{AgentService, CommentService, DecisionService, IssueService, RunService};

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
    /// The name of the agent the workflow gives the task to if the person
    /// continues; none when it names nobody or the task goes to a person.
    pub next_agent: Option<String>,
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
/// that stops a turn. `kind` is the decision's kind. Every stop reads as one
/// of two reasons: "unable to go on …" or "having made a choice you may want
/// to overrule". The words for `a_decision` and `something_else` stay for
/// tasks still blocked on a stop stored before those answers were retired.
pub(crate) fn reading_words(kind: &str, answer: &str) -> Option<String> {
    let words = match (kind, answer) {
        ("turn_ending", "could_not_do") => "unable to go on: it says the work could not be done",
        ("turn_ending", "asking_a_person") => "unable to go on until you answer",
        ("needs_person", "an_answer") => "unable to go on without an answer or a decision from you",
        ("needs_person", "an_overrule") => "having made a choice you may want to overrule",
        ("needs_person", "a_secret") => {
            "unable to go on without a secret, key or sign-in only you can give"
        }
        ("needs_person", "access") => {
            "unable to go on without access or a permission only you can grant"
        }
        ("needs_person", "a_decision") => "needing a decision or an answer from you",
        ("needs_person", "something_else") => "needing something only a person can supply",
        _ => return None,
    };
    Some(words.to_string())
}

/// Whether `reading` stops a turn recorded as done, by the rule of
/// [`decision::reads_as_stop`].
pub(crate) fn stop_for(reading: &TurnReading) -> Option<Stop> {
    let (kind, probability) = decision::reads_as_stop(
        reading.ending.as_ref().map(|(_, answer)| answer),
        reading.needs_person.as_ref().map(|(_, answer)| answer),
    )?;
    let chosen = match kind {
        "needs_person" => reading.needs_person.as_ref(),
        _ => reading.ending.as_ref(),
    };
    let (id, answer) = chosen?;
    Some(Stop {
        decision: *id,
        probability,
        read: reading_words(kind, &answer.answer)?,
    })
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

/// The note pinned on a task a reading stopped. Its closing sentence names
/// the card's two buttons: send an answer to `agent`, or continue to `next`.
fn stop_note(model: &str, agent: &str, next: Option<&str>, stop: &Stop) -> String {
    let continue_to = match next {
        Some(next) => format!("continue to {next}"),
        None => "continue".to_string(),
    };
    format!(
        "{reader} read {agent}'s closing message as {read} ({p:.2}), though the turn was recorded as done, so the task waits for you instead of going to the next agent. The message is {agent}'s last message. Send an answer to {agent} to give it another turn with your answer, or {continue_to} if the turn was finished.",
        reader = decision::short_name(model),
        read = stop.read,
        p = stop.probability,
    )
}

/// The status a stopped task returns to when the turn is passed.
fn restored_status(issue: &Issue) -> Option<IssueStatus> {
    hulahoop_core::resume_to(
        issue
            .status_before_blocked
            .as_deref()
            .and_then(IssueStatus::parse),
    )
}

impl Engine {
    /// What the decision model is told about a turn besides its closing
    /// message. The purpose comes from the agent's own instructions; an
    /// onboarding turn does not run on them, so it gets none. A failed lookup
    /// only leaves the purpose out: it never fails the completion.
    pub(crate) async fn turn_facts(
        &self,
        run: &Run,
        issue: &Issue,
        changed_files: usize,
        plan: bool,
    ) -> TurnFacts {
        let purpose = match issue.onboards_repo_id {
            Some(_) => None,
            None => match AgentService::new(&self.db).find(run.agent_id).await {
                Ok(agent) => agent.and_then(|agent| decision::purpose_of(&agent.agents_md)),
                Err(error) => {
                    tracing::warn!(run_id = %run.id, %error, "could not read the agent's instructions");
                    None
                }
            },
        };
        TurnFacts {
            purpose,
            changed_files,
            plan,
            no_repository: run.repo_id.is_none(),
        }
    }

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
        let next = self.next_at_stop(run).await;
        self.comment_on_run(
            run.issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &stop_note(&reading.model, &agent, next.as_deref(), &stop),
            true,
            Some(run.id),
        )
        .await?;
        self.transition(run.issue_id, IssueEvent::Blocked).await?;
        Ok(true)
    }

    /// The name of the agent a continue would hand the task to, read before
    /// the stop blocks it. A failure only leaves the name out: the note must
    /// still be written.
    async fn next_at_stop(&self, run: &Run) -> Option<String> {
        let next = async {
            let issue = IssueService::new(&self.db).get(run.issue_id).await?;
            self.agent_after_turn(&issue, issue.status_enum(), run.agent_id)
                .await
        };
        match next.await {
            Ok(agent) => agent.map(|agent| agent.name),
            Err(error) => {
                tracing::warn!(issue = %run.issue_id, "the next agent after a stop could not be read: {error:#}");
                None
            }
        }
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
        let next_agent = match restored_status(issue) {
            Some(status) => self
                .agent_after_turn(issue, status, run.agent_id)
                .await?
                .map(|agent| agent.name),
            None => None,
        };
        Ok(Some(StoppedTurn {
            run_id: run.id,
            agent,
            next_agent,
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
        let restored = restored_status(&issue).ok_or_else(|| {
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
                replies: None,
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
