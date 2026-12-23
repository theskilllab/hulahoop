//! A turn that failed and will not start again by itself.
//!
//! The task used to stay where it was, idle, with nothing to say so but the
//! failed run on its own screen. It goes to a person instead: Blocked, with
//! the reason pinned by the server, which is what the Inbox lists. Resuming it
//! runs the same agent again, as "run again" does.

use super::*;
use crate::decision;
use crate::failures::FailureReading;
use crate::services::run_readings::RunReading;
use crate::services::{IssueService, RunService};
use crate::stuck;
use hulahoop_core::StopKind;

/// How the runner says a failed turn ended, beyond its error.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Ended {
    /// The runner started the turn once more in its session after the
    /// harness quit.
    pub tried_again: bool,
    /// The harness's last ending was its own expired-session error, after
    /// the runner's try on the current sign-in.
    pub session_expired: bool,
    /// How many times Hulahoop ran the turn again by itself before this
    /// failure.
    pub ran_again: u32,
}

impl RunCompletion {
    /// How the runner says the turn ended.
    pub(super) fn ended(&self) -> Ended {
        Ended {
            tried_again: self.tried_again,
            session_expired: self.session_expired,
            ran_again: 0,
        }
    }
}

/// Hulahoop's own advice on a failure note, as a value, so the reading's
/// action can be left out where the advice already says it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Advice {
    Setup,
    SignInExpired,
    LoginRefused,
    Quota,
    RateLimit,
    WrongModel,
}

impl Advice {
    /// The sentence a person reads, naming the `login` the run used.
    fn sentence(self, login: Option<&str>) -> String {
        let login = login.unwrap_or("agent's");
        match self {
            Self::Setup => "Fix the repository's setup command in its settings, or what it needs, then resume."
                .to_string(),
            Self::SignInExpired => format!(
                "The {login} sign-in expired and could not be renewed. Sign in again in Connectors, then resume."
            ),
            Self::LoginRefused => {
                format!("The {login} login was refused. Check it in Connectors before resuming.")
            }
            Self::Quota => format!(
                "The {login} plan's usage limit or credit is used up. Wait for it to reset, or give the agent another model."
            ),
            Self::RateLimit => {
                "The model's provider asked to slow down. Give it a few minutes.".to_string()
            }
            Self::WrongModel => {
                "The agent's model does not exist or is not available to this account. Change it in Agents."
                    .to_string()
            }
        }
    }
}

/// What a person is told to do about a failure, by its category. Nothing for
/// a category whose reason already says it.
fn advice(category: Option<&str>, ended: Ended) -> Option<Advice> {
    // A sign-in read as expired that failed again on the current one needs
    // the person as much as the harness's own expired-session ending does.
    if ended.session_expired || (category == Some("auth") && ended.ran_again > 0) {
        return Some(Advice::SignInExpired);
    }
    match category? {
        "auth" => Some(Advice::LoginRefused),
        "quota" => Some(Advice::Quota),
        "rate_limit" => Some(Advice::RateLimit),
        "wrong_model" => Some(Advice::WrongModel),
        _ => None,
    }
}

/// Whether the note already says what the reading's `action` says: in
/// Hulahoop's own `advice`, or, for `resume`, in the closing Resume sentence.
/// Decided by key, never by comparing text, so a new action or category is
/// one row.
fn says_already(action: &str, advice: Option<Advice>) -> bool {
    match action {
        "resume" => true,
        "fix_setup" => advice == Some(Advice::Setup),
        "sign_in_again" => matches!(advice, Some(Advice::SignInExpired | Advice::LoginRefused)),
        "wait" => matches!(advice, Some(Advice::Quota | Advice::RateLimit)),
        _ => false,
    }
}

/// The opening of a failure note and its quoted lines. With a reading, the
/// opening names the cause and its reader, and the reading's line follows the
/// error's only when it is another line.
fn opening(agent: &str, again: &str, reason: &str, stuck: Option<&RunReading>) -> String {
    let Some(stuck) = stuck else {
        return format!("{agent}'s run failed{again}:\n\n> {reason}\n\n");
    };
    let mut opening = format!(
        "**{agent}'s run failed{again}:** {} (as {} reads it, {:.2}).\n\n> {reason}\n\n",
        stuck::cause_clause(&stuck.cause),
        decision::short_name(&stuck.model),
        stuck.probability,
    );
    if !quotes_first_line(stuck, reason) {
        opening.push_str(&format!(
            "It points at this line of {}:\n\n> {}\n\n",
            stuck::place(&stuck.quote_from),
            stuck.quote,
        ));
    }
    opening
}

/// Whether the reading quotes the error's first line, `reason`. A prefix
/// counts: a reading stores at most 300 characters of a line.
fn quotes_first_line(stuck: &RunReading, reason: &str) -> bool {
    let quote = stuck.quote.trim();
    stuck.quote_from == "error" && !quote.is_empty() && reason.starts_with(quote)
}

/// The note pinned on a task whose turn failed, with the decision model's
/// reading when it was the one acted on, and the stored reading of why the
/// task is stuck when there is one.
pub(super) fn failure_note(
    agent: &str,
    run: &Run,
    ended: Ended,
    reading: Option<&FailureReading>,
    stuck: Option<&RunReading>,
) -> String {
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
    let mut note = opening(agent, again, &reason, stuck);
    let output = setup_output(run);
    let advice = if output.is_some() {
        Some(Advice::Setup)
    } else {
        advice(run.failure_category.as_deref(), ended)
    };
    if let Some(output) = output {
        note.push_str(&format!("```\n{output}\n```\n\n"));
    }
    if let Some(advice) = advice {
        note.push_str(&advice.sentence(run.credential_source.as_deref()));
        note.push(' ');
    }
    if let Some(action) = stuck
        .and_then(|stuck| stuck.action.as_deref())
        .filter(|action| !says_already(action, advice))
        .and_then(stuck::action_sentence)
    {
        note.push_str(action);
        note.push(' ');
    }
    if let Some(line) = reading.and_then(FailureReading::read_as) {
        note.push_str(&line);
        note.push(' ');
    }
    if ended.ran_again > 0 {
        let times = if ended.ran_again == 1 {
            "time"
        } else {
            "times"
        };
        note.push_str(&format!(
            "Hulahoop ran this turn again by itself {} {times} and it failed the same way. ",
            ended.ran_again
        ));
    }
    note.push_str(&format!(
        "Resume runs {agent} again; the run's output is in its log."
    ));
    note
}

/// How many lines of a setup command's output the note quotes, as many as
/// the runner sends.
const SETUP_OUTPUT_LINES: usize = 20;

/// The output a failed setup command left, when `run` stopped because its
/// setup failed and there is output after the error's first line.
fn setup_output(run: &Run) -> Option<String> {
    if run.stop() != Some(StopKind::Setup) {
        return None;
    }
    let error = run.error.as_deref()?;
    let lines: Vec<&str> = error.lines().skip(1).collect();
    let output = lines[lines.len().saturating_sub(SETUP_OUTPUT_LINES)..].join("\n");
    // A fence inside the output would end the code block early.
    let output = output.replace("```", "'''");
    (!output.trim().is_empty()).then_some(output)
}

impl Engine {
    /// Block the task of a failed run, with the reason pinned and tied to the
    /// run: the run is what [`Self::run_failed_turn_again`] starts again.
    pub(crate) async fn hand_failure_to_person(&self, run_id: Uuid, ended: Ended) -> Result<()> {
        self.hand_failure_read(run_id, ended, None).await
    }

    /// [`Self::hand_failure_to_person`], with the reading the note names.
    pub(crate) async fn hand_failure_read(
        &self,
        run_id: Uuid,
        ended: Ended,
        reading: Option<&FailureReading>,
    ) -> Result<()> {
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
        // Read before the note is written, so the note is written once.
        let stuck = self.read_stuck(&run).await;
        let note = failure_note(&agent, &run, ended, reading, stuck.as_ref());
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
