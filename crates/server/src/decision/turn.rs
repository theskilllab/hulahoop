//! The two questions asked about a turn's closing message, and the rule that
//! reads their answers as a stop: a turn recorded as done waits for a person
//! only when the agent cannot go on without one, or made a choice it says the
//! person may want to overrule. A caveat does not stop the work; the next
//! agent, the Reviewer and the person still read it in the message.

use serde_json::{json, Value};

use super::Reading;

/// How an agent's turn ended, read from its closing message.
pub const ENDINGS: [&str; 6] = [
    "done",
    "handing_over",
    "asking_a_person",
    "could_not_do",
    "approved",
    "changes_requested",
];

/// What the work on a task must wait for a person for: four answers that let
/// it go on, then the four of [`BLOCKING_NEEDS`].
pub const NEEDS: [&str; 8] = [
    "nothing",
    "a_warning",
    "unverified",
    "for_later",
    "an_answer",
    "an_overrule",
    "a_secret",
    "access",
];

/// The needs that stop a turn recorded as done. Rows stored before v0.1.4
/// may hold `a_decision` or `something_else`, which are no longer offered and
/// never stop a fresh reading.
pub const BLOCKING_NEEDS: [&str; 4] = ["an_answer", "an_overrule", "a_secret", "access"];

/// The probability at or above which a reading sends a turn recorded as done
/// to a person. The one right stop observed was read at 0.78 and the wrong
/// ones between 0.74 and 0.91, so no bar separates them: what keeps a caveat
/// from stopping is which answers stop, not this number. A false stop is not
/// cheap: resuming it gives the agent an empty turn, and that turn tends to
/// interrupt the person again.
pub const STOP_THRESHOLD: f64 = 0.7;

/// Whether a `needs_person` answer stops the work.
pub fn need_blocks(answer: &str) -> bool {
    BLOCKING_NEEDS.contains(&answer)
}

/// Which reading stops a turn recorded as done, as its decision kind
/// (`needs_person` or `turn_ending`) and probability; `None` lets the turn go
/// on. The need is weighed first because it says which of the two reasons
/// applies. An ending read as asking is let through when the need question is
/// sure the message only reports; "could not do" is not, since it says the
/// work is not there.
pub fn reads_as_stop(
    ending: Option<&Reading>,
    needs: Option<&Reading>,
) -> Option<(&'static str, f64)> {
    let sure = |reading: &&Reading| reading.probability >= STOP_THRESHOLD;
    let need = needs.filter(sure);
    let ending = ending.filter(sure);
    if let Some(need) = need.filter(|need| need_blocks(&need.answer)) {
        return Some(("needs_person", need.probability));
    }
    let ending = ending?;
    let caveat = need.is_some_and(|need| NEEDS.contains(&need.answer.as_str()));
    let stops = match ending.answer.as_str() {
        "could_not_do" => true,
        "asking_a_person" => !caveat,
        _ => false,
    };
    stops.then_some(("turn_ending", ending.probability))
}

/// The two questions asked about a closing message.
pub fn turn_questions(changed_files: usize) -> Value {
    json!({
        "ending": {
            "type": "choice",
            "instructions": format!(
                "This is the closing message of a coding agent's turn on a task. The turn changed {changed_files} file(s). How did the turn end?"
            ),
            "criteria": {
                "done": "The agent says its own work on the task is complete. A warning, something it could not verify, or something left for a person to look at later does not change this.",
                "handing_over": "The agent did part of the work and passes the rest to the next agent, without asking anyone anything.",
                "asking_a_person": "The agent puts a question or a decision to a person and says it will not go on until it is answered. Reporting a limit, or naming something a person could do later, is not asking.",
                "could_not_do": "The agent says it did not do the work this turn was for, or cannot go on. Work that is done with one part left out or passed to someone else is not this.",
                "approved": "The agent reviewed someone else's work and accepts it.",
                "changes_requested": "The agent reviewed someone else's work and wants it changed before it is accepted."
            }
        },
        "needs_person": {
            "type": "choice",
            "instructions": "This is the closing message of a coding agent's turn on a task. Agents are told to be candid about limits, and a caveat is not a request. What, if anything, must the work on this task wait for a person for?",
            "criteria": {
                "nothing": "The message reports the work and asks for nothing. Work can continue without a person.",
                "a_warning": "The agent warns of a risk or a limit, such as a size, a cost or something fragile, and the work goes on. It does not ask to wait.",
                "unverified": "The agent says it could not check, confirm or try something, and reports it or passes it to the next agent. It does not ask to wait.",
                "for_later": "Something only a person can look at or do, such as trying it in the running app or a change outside this repository, that the work on this task does not wait for.",
                "an_answer": "The agent puts a question or a decision to a person and cannot continue or finish the task without the reply.",
                "an_overrule": "The agent decided something the task or the plan had left open, and says the person may want to reject or change it before work builds on it.",
                "a_secret": "A key, password, token or sign-in the work cannot proceed without.",
                "access": "A permission, an account or a system the work cannot proceed without. Something the agent could not reach but reported and worked around is not this."
            }
        }
    })
}

#[cfg(test)]
mod tests;
