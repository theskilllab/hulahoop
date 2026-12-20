//! The wording of an agent's activity log: plain sentences from the rows a
//! turn leaves. Pure functions; nothing here reads the database.

use sea_orm::FromQueryResult;
use uuid::Uuid;

/// The longest a line's quoted text gets, in characters, before it is cut.
const MAX_CHARS: usize = 140;

/// A person's stop is the only writer of this error (`Engine::cancel_run`).
const CANCELLED_BY_A_PERSON: &str = "cancelled by a human";

/// What the log needs to know of a run.
#[derive(Debug, Clone, FromQueryResult)]
pub(super) struct RunFacts {
    pub id: Uuid,
    pub status: String,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub failure_category: Option<String>,
    pub additions: Option<i64>,
    pub deletions: Option<i64>,
    pub issue_key: String,
    pub title: String,
}

/// A comment an agent left at the end of a run's turn.
#[derive(Debug, Clone)]
pub(super) struct AgentNote {
    pub run_id: Uuid,
    pub pinned: bool,
    pub body: String,
}

/// How a turn ended, as a line: its kind, its text and whether it failed.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ending {
    pub kind: &'static str,
    pub text: String,
    pub failed: bool,
}

/// The first line of `text` that is not blank, without heading marks, cut to
/// [`MAX_CHARS`] with `…`. `None` when there is no such line.
pub(super) fn first_line(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())?;
    if line.chars().count() <= MAX_CHARS {
        return Some(line.to_string());
    }
    let cut: String = line.chars().take(MAX_CHARS).collect();
    Some(format!("{cut}…"))
}

/// "Picked up EX-1: <title>".
pub(super) fn picked_up(run: &RunFacts) -> String {
    match first_line(&run.title) {
        Some(title) => format!("Picked up {}: {title}", run.issue_key),
        None => format!("Picked up {}", run.issue_key),
    }
}

/// "Opened pull request #1", or "Updated pull request #1 (+120 −14)" for a
/// later push, with the pushed run's counts when both are known.
pub(super) fn pull_request(number: i64, first: bool, run: &RunFacts) -> String {
    if first {
        return format!("Opened pull request #{number}");
    }
    match (run.additions, run.deletions) {
        (Some(added), Some(removed)) => {
            format!("Updated pull request #{number} (+{added} \u{2212}{removed})")
        }
        _ => format!("Updated pull request #{number}"),
    }
}

/// The line a turn's end gives; `None` for a status that has no ending line.
/// `notes` are the run's agent comments, oldest first.
pub(super) fn ending(run: &RunFacts, notes: &[&AgentNote]) -> Option<Ending> {
    let line = |kind, text: String, failed| Some(Ending { kind, text, failed });
    match run.status.as_str() {
        "succeeded" => Some(succeeded(run, notes)),
        "failed" => match failure_reason(run) {
            Some(reason) => line("failed", format!("Failed: {reason}"), true),
            None => line("failed", "Failed.".into(), true),
        },
        "timed_out" => line("timed_out", "Ran out of time".into(), true),
        "cancelled" if run.error.as_deref() == Some(CANCELLED_BY_A_PERSON) => {
            line("stopped", "Stopped by a person".into(), false)
        }
        "cancelled" => line("stopped", "Stopped.".into(), false),
        _ => None,
    }
}

/// A turn that asked gives its question instead of a "Finished" line: the
/// summary of such a turn is the question's preamble.
fn succeeded(run: &RunFacts, notes: &[&AgentNote]) -> Ending {
    if let Some(question) = notes.iter().find(|note| note.pinned) {
        let text = match first_line(&question.body) {
            Some(first) => format!("Stopped to ask: {first}"),
            None => "Stopped to ask.".into(),
        };
        return Ending {
            kind: "asked",
            text,
            failed: false,
        };
    }
    let what = run
        .summary
        .as_deref()
        .and_then(first_line)
        .or_else(|| handover(notes).and_then(first_line));
    Ending {
        kind: "finished",
        text: what.map_or_else(|| "Finished.".into(), |what| format!("Finished: {what}")),
        failed: false,
    }
}

/// The note the agent left at the end of its turn, not the comment that
/// announced its pull request.
fn handover<'a>(notes: &[&'a AgentNote]) -> Option<&'a str> {
    notes
        .iter()
        .find(|note| !note.pinned && !note.body.starts_with("Opened pull request #"))
        .map(|note| note.body.as_str())
}

/// Why a run failed, in plain words: its category's words, or else the
/// first line of its error cut before any JSON.
fn failure_reason(run: &RunFacts) -> Option<String> {
    if let Some(words) = run.failure_category.as_deref().and_then(category_words) {
        return Some(words.to_string());
    }
    let error = first_line(run.error.as_deref()?)?;
    let before_json = error.split('{').next().unwrap_or_default();
    let reason = before_json.trim_end_matches([' ', ':']);
    (!reason.is_empty()).then(|| reason.to_string())
}

/// The words for a failure category; `None` for one that says nothing a
/// person could act on (`provider`, `other`, an unknown one).
fn category_words(category: &str) -> Option<&'static str> {
    Some(match category {
        "auth" => "the sign-in was missing, expired or refused",
        "rate_limit" => "the provider asked to slow down",
        "network" => "a network request failed",
        "quota" => "a plan's usage limit or credit was used up",
        "wrong_model" => "the agent's model does not exist or is not available",
        "out_of_memory" => "it ran out of memory",
        "killed" => "the process was stopped from outside",
        "timeout" => "it ran out of time",
        "test_failure" => "tests, a build or a check failed",
        "conflict" => "a version-control conflict",
        "setup" => "the checkout could not be set up",
        "task" => "the task cannot be done as written",
        "runner" => "the runner or the server lost the run",
        "frozen_tests" => "it changed a frozen test",
        "artifact_limit" => "its files went over the size limit",
        _ => return None,
    })
}
