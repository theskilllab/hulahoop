//! The three questions asked about a failed run, in one request.

use super::material::Material;
use super::{ACTIONS, CAUSES};
use serde_json::{json, Map, Value};

/// The `stuck_line` option for "none of these lines".
pub(super) const NO_LINE: &str = "none";

/// What kind of cause, which line shows it, and what a person can do.
pub(super) fn questions(material: &Material) -> Value {
    let causes: Map<String, Value> = CAUSES
        .iter()
        .map(|cause| (cause.key.to_string(), json!(cause.criterion)))
        .collect();
    let mut lines: Map<String, Value> = material
        .lines()
        .iter()
        .map(|line| (line.key.clone(), json!(line.text)))
        .collect();
    lines.insert(
        NO_LINE.to_string(),
        json!("No line shown here is the cause"),
    );
    let actions: Map<String, Value> = ACTIONS
        .iter()
        .map(|action| (action.key.to_string(), json!(action.criterion)))
        .collect();
    json!({
        "stuck_cause": {
            "type": "choice",
            "instructions": "These are the error a coding agent's run failed with and the last lines of its setup log and output, each line under its key. What most likely caused the failure?",
            "criteria": causes,
        },
        "stuck_line": {
            "type": "choice",
            "instructions": "Which one line shows the cause of the failure most directly? Each option is a line of the text, by its key.",
            "criteria": lines,
        },
        "stuck_action": {
            "type": "choice",
            "instructions": "The task is stopped until a person acts. What should the person do so the next run succeeds?",
            "criteria": actions,
        },
    })
}
