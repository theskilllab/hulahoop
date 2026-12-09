//! Why a stuck task is stuck, in plain words: the decision model's reading of
//! a failed run that was handed to a person.
//!
//! The model cannot write text, so it chooses: a kind of cause, one line it
//! was shown, and one of the actions the app offers. The sentences are
//! Hulahoop's, worded here from those choices, and the line is copied from
//! the run's own output, so nothing in a reading is invented. A reading is
//! shown only; nothing acts on it.

mod material;
mod questions;
mod read;
mod secrets;

use crate::decision;
use crate::services::run_readings::RunReading;

/// One kind of cause: how the model is told about it and what a person reads.
struct Cause {
    key: &'static str,
    criterion: &'static str,
    sentence: &'static str,
}

/// The kinds of cause the model chooses among, `other` last. A sentence says
/// what happened without naming a tool: Hulahoop knows no tools.
const CAUSES: [Cause; 13] = [
    Cause {
        key: "conflict",
        criterion: "A file was left in a merge, rebase or version-control conflict.",
        sentence: "A file was left in a version-control conflict.",
    },
    Cause {
        key: "setup",
        criterion:
            "The repository's setup or install command failed for a reason other than those below.",
        sentence: "The repository's setup command failed.",
    },
    Cause {
        key: "missing_program",
        criterion: "A program, command or tool the run needed is not installed or not on the path.",
        sentence: "A program the run needed is not installed where it ran.",
    },
    Cause {
        key: "auth",
        criterion: "A login, token or API key was missing, expired or refused.",
        sentence: "A sign-in or key was missing, expired or refused.",
    },
    Cause {
        key: "rate_limit",
        criterion: "A provider asked to slow down: too many requests for now.",
        sentence: "A provider asked the run to slow down.",
    },
    Cause {
        key: "quota",
        criterion: "A plan's usage limit or credit balance was used up.",
        sentence: "A plan's usage limit or credit was used up.",
    },
    Cause {
        key: "wrong_model",
        criterion: "The model named does not exist or is not available to this account.",
        sentence: "The agent's model does not exist or is not available to this account.",
    },
    Cause {
        key: "out_of_memory",
        criterion: "A process ran out of memory.",
        sentence: "A process ran out of memory.",
    },
    Cause {
        key: "timeout",
        criterion: "The run, or a step of it, took longer than it was allowed.",
        sentence: "The run took longer than it was allowed.",
    },
    Cause {
        key: "test_failure",
        criterion: "Tests, a build, a lint or a format check failed.",
        sentence: "Tests, a build or a check failed.",
    },
    Cause {
        key: "network",
        criterion: "A network request failed: a host could not be reached, resolved or answered.",
        sentence: "A network request failed.",
    },
    Cause {
        key: "disk_full",
        criterion: "The disk or a quota on it was full.",
        sentence: "The disk was full.",
    },
    Cause {
        key: "other",
        criterion: "None of the above.",
        sentence: "The run stopped for a reason outside Hulahoop's list.",
    },
];

/// One thing a person can do in the app about a stuck task.
struct Action {
    key: &'static str,
    criterion: &'static str,
    sentence: &'static str,
}

/// The actions the model chooses among: only what the app can do.
const ACTIONS: [Action; 5] = [
    Action {
        key: "resume",
        criterion: "Running the same turn again is likely to work: the fault passed or was outside the task.",
        sentence: "Resume the task to run the turn again.",
    },
    Action {
        key: "sign_in_again",
        criterion: "A login or key must be renewed or replaced first.",
        sentence: "Sign in again in Connectors, then resume.",
    },
    Action {
        key: "fix_setup",
        criterion: "The repository, its setup command or what that command needs must be fixed first.",
        sentence: "Fix the setup command, or what it needs, in the repository's settings, then resume.",
    },
    Action {
        key: "edit_task",
        criterion: "The agent needs to be told something about the task before it runs again.",
        sentence: "Edit the task so the next turn is told about this, then resume.",
    },
    Action {
        key: "wait",
        criterion: "A limit has to reset or a service has to come back first.",
        sentence: "Wait a few minutes, then resume.",
    },
];

/// Whether `cause` is one of the causes the model is offered.
fn is_cause(cause: &str) -> bool {
    CAUSES.iter().any(|known| known.key == cause)
}

/// What a person reads for a cause key. A key no longer in the list reads as
/// `other`, so an old reading still says something true.
pub fn cause_sentence(cause: &str) -> &'static str {
    CAUSES
        .iter()
        .find(|known| known.key == cause)
        .unwrap_or(&CAUSES[CAUSES.len() - 1])
        .sentence
}

/// What a person reads for an action key; none for an unknown one.
pub fn action_sentence(action: &str) -> Option<&'static str> {
    ACTIONS
        .iter()
        .find(|known| known.key == action)
        .map(|known| known.sentence)
}

/// Where a quoted line was, as a sentence says it.
fn place(quote_from: &str) -> &'static str {
    match quote_from {
        "error" => "the error",
        "setup_log" => "the setup log",
        _ => "the run's output",
    }
}

/// The Markdown put on top of a failure note: who read it and how surely,
/// the cause, the quoted line and the action, then a rule before the note.
pub fn head(reading: &RunReading) -> String {
    let mut head = format!(
        "**Why, as {} reads it ({:.2}):** {} It points at this line of {}:\n\n> {}\n\n",
        decision::short_name(&reading.model),
        reading.probability,
        cause_sentence(&reading.cause),
        place(&reading.quote_from),
        reading.quote,
    );
    if let Some(action) = reading.action.as_deref().and_then(action_sentence) {
        head.push_str(action);
        head.push_str("\n\n");
    }
    head.push_str("---\n\n");
    head
}

#[cfg(test)]
mod tests;
