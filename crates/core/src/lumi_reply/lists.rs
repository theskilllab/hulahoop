//! The two lists Lumi's answer may carry beside its reply: quick replies the
//! person can pick (`chips`) and what Lumi chose not to do (`skipped`).
//!
//! The runner reads them from the model's text and the server again from the
//! job result, so both apply the same limits through these functions.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A chip longer than this is dropped rather than cut: a cut chip would be
/// sent back as a garbled question.
const MAX_CHIP_CHARS: usize = 60;
const MAX_CHIPS: usize = 4;
const MAX_REASON_CHARS: usize = 200;
const MAX_TASK_CHARS: usize = 40;
const MAX_SKIPPED: usize = 20;

/// Something Lumi chose not to do, with the reason it gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LumiSkipped {
    /// The task it concerns, as Lumi wrote its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Why Lumi left it, at most 200 characters.
    pub reason: String,
}

/// The `chips` of an answer object: trimmed strings of at most 60
/// characters, the first four kept.
pub fn lumi_chips(answer: &Value) -> Vec<String> {
    let Some(entries) = answer.get("chips").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|chip| !chip.is_empty() && chip.chars().count() <= MAX_CHIP_CHARS)
        .take(MAX_CHIPS)
        .map(str::to_string)
        .collect()
}

/// The `skipped` entries of an answer object: each with a reason, the first
/// twenty kept.
pub fn lumi_skipped(answer: &Value) -> Vec<LumiSkipped> {
    let Some(entries) = answer.get("skipped").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(skipped_entry)
        .take(MAX_SKIPPED)
        .collect()
}

fn skipped_entry(entry: &Value) -> Option<LumiSkipped> {
    let reason = entry
        .get("reason")
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty())?;
    let task = entry
        .get("task")
        .and_then(Value::as_str)
        .filter(|task| !task.is_empty() && task.chars().count() <= MAX_TASK_CHARS);
    Some(LumiSkipped {
        task: task.map(str::to_string),
        reason: reason.chars().take(MAX_REASON_CHARS).collect(),
    })
}
