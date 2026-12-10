//! A turn that failed and will not start again by itself.
//!
//! The task used to stay where it was, idle, with nothing to say so but the
//! failed run on its own screen. It goes to a person instead: Blocked, with
//! the reason pinned by the server, which is what the Inbox lists. Resuming it
//! runs the same agent again, as "run again" does.

use super::*;
use crate::resume;
use crate::services::{IssueService, RunService};
use crate::stuck;
use hulahoop_core::SETUP_FAILURE_OPENING;

/// How the runner says a failed turn ended, beyond its error.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Ended {
    /// The runner started the turn once more in its session after the
    /// harness quit.
    pub tried_again: bool,
    /// The harness's last ending was its own expired-session error, after
    /// the runner's try on the current sign-in.
    pub session_expired: bool,
}

impl RunCompletion {
    /// How the runner says the turn ended.
    pub(super) fn ended(&self) -> Ended {
        Ended {
            tried_again: self.tried_again,
            session_expired: self.session_expired,
        }
    }
}

/// What a person is told to do about a failure, by its category. Nothing for
/// a category whose reason already says it.
fn advice(category: Option<&str>, login: Option<&str>, ended: Ended) -> Option<String> {
    let login = login.unwrap_or("agent's");
    if ended.session_expired {
        return Some(format!(
            "The {login} sign-in expired and could not be renewed. Sign in again in Connectors, then resume."
        ));
    }
    match category? {
        "auth" => Some(format!(
            "The {login} login was refused. Check it in Connectors before resuming."
        )),
        "quota" => Some(format!(
            "The {login} plan's usage limit or credit is used up. Wait for it to reset, or give the agent another model."
        )),
        "rate_limit" => {
            Some("The model's provider asked to slow down. Give it a few minutes.".to_string())
        }
        "wrong_model" => Some(
            "The agent's model does not exist or is not available to this account. Change it in Agents."
                .to_string(),
        ),
        _ => None,
    }
}

/// The note pinned on a task whose turn failed.
pub(super) fn failure_note(agent: &str, run: &Run, ended: Ended) -> String {
    let reason = match run.error.as_deref().and_then(|error| error.lines().next()) {
        Some(line) if !line.trim().is_empty() => line.trim().to_string(),
        _ if run.status == RunStatus::TimedOut.as_str() => "it ran out of time".to_string(),
        _ => "it left no reason".to_string(),
    };
    let again = if ended.tried_again {
        ", and failed again when the runner started it once more in the same session"
    } else {
        ""
    };
    let mut note = format!("{agent}'s run failed{again}:\n\n> {reason}\n\n");
    if let Some(output) = run.error.as_deref().and_then(setup_output) {
        note.push_str(&format!(
            "```\n{output}\n```\n\nFix the repository's setup command in its settings, or what it needs, then resume. "
        ));
    } else if let Some(advice) = advice(
        run.failure_category.as_deref(),
        run.credential_source.as_deref(),
        ended,
    ) {
        note.push_str(&advice);
        note.push(' ');
    }
    note.push_str(&format!(
        "Resume runs {agent} again; the run's output is in its log."
    ));
    note
}

/// How many lines of a setup command's output the note quotes, as many as
/// the runner sends.
const SETUP_OUTPUT_LINES: usize = 20;

/// The output a failed setup command left, when `error` is the reason the
/// runner gives for one and there is output after its first line.
fn setup_output(error: &str) -> Option<String> {
    if !error.starts_with(SETUP_FAILURE_OPENING) {
        return None;
    }
    let lines: Vec<&str> = error.lines().skip(1).collect();
    let output = lines[lines.len().saturating_sub(SETUP_OUTPUT_LINES)..].join("\n");
    // A fence inside the output would end the code block early.
    let output = output.replace("```", "'''");
    (!output.trim().is_empty()).then_some(output)
}

impl Engine {
    /// What follows a run that ended without finishing its turn.
    ///
    /// A run the host cut short is left for the sweep, which tries it once
    /// more by itself (`resume_owed_turns`). Any other goes to a person.
    pub(super) async fn after_unfinished_run(&self, run: &Run, error: Option<&str>, ended: Ended) {
        if !error.is_some_and(resume::host_lost) {
            match self.hand_failure_to_person(run.id, ended).await {
                Ok(()) => return,
                Err(error) => {
                    tracing::warn!(run = %run.id, "handing a failed run to a person: {error:#}");
                }
            }
        }
        let _ = self.transition(run.issue_id, IssueEvent::CancelRun).await;
    }

    /// Block the task of a failed run, with the reason pinned and tied to the
    /// run: the run is what [`Self::run_failed_turn_again`] starts again.
    pub(crate) async fn hand_failure_to_person(&self, run_id: Uuid, ended: Ended) -> Result<()> {
        let run = RunService::new(&self.db).get(run_id).await?;
        // Checked before the note is written: a task that cannot be blocked
        // must not collect a note each time this is tried.
        let status = IssueService::new(&self.db)
            .get(run.issue_id)
            .await?
            .status_enum();
        if !(status.is_active() || status == IssueStatus::Backlog) {
            bail!("a task that is {status} cannot be blocked");
        }
        let agent = self
            .author_name("agent", Some(&run.agent_id.to_string()))
            .await?;
        let mut note = failure_note(&agent, &run, ended);
        // Read before the note is written, so the note is written once.
        if let Some(reading) = self.read_stuck(&run).await {
            note.insert_str(0, &stuck::head(&reading));
        }
        self.comment_on_run(
            run.issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &note,
            true,
            Some(run.id),
        )
        .await?;
        self.transition(run.issue_id, IssueEvent::Blocked).await?;
        Ok(())
    }

    /// Start the agent of `failed` once more, on the turn it did not finish,
    /// or after a succeeded turn a reading stopped. Like "run again", this
    /// spends none of the task's turns.
    pub(super) async fn run_failed_turn_again(&self, issue_id: Uuid, failed: Uuid) -> Result<()> {
        let Some(run) = RunService::new(&self.db).find(failed).await? else {
            return Ok(());
        };
        // A turn that succeeded and was stopped by a reading of its message
        // did its work: the next turn starts from its head, not from before it.
        let parent = if run.status_enum() == RunStatus::Succeeded {
            Some(run.id)
        } else {
            run.parent_run_id
        };
        Box::pin(self.start_run(issue_id, Some(run.agent_id), parent)).await?;
        Ok(())
    }
}
