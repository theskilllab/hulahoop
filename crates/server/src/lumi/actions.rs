//! How a changing call Lumi made is told: the panel's row ("Moved HUL-3 to
//! todo") and the task's activity row ("moved this task to todo"), built from
//! the tool's entry in `mcp/effects.rs` and the call's recorded arguments.

use crate::mcp::effects::{self, Effect, Undo};
use serde_json::{Map, Value};

/// A task named from the call's `task` argument is cut to this, so a long
/// argument never fills the row.
const MAX_TASK_CHARS: usize = 40;
/// A placeholder's value is cut to this.
const MAX_VALUE_CHARS: usize = 80;

/// A changing call, told for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Told {
    /// The panel's row: "Moved HUL-3 to todo".
    pub text: String,
    /// The task's activity row: "moved this task to todo".
    pub activity: String,
    /// The heading the row is listed under, if any.
    pub group: Option<&'static str>,
    /// Whether the change can never be undone.
    pub never: bool,
}

/// How the call of `tool` with the recorded `arguments` is told, or `None`
/// for a tool that only reads. `key` is the key of the task the call touched;
/// `touched` says whether it touched one.
pub(crate) fn told(tool: &str, arguments: &str, key: Option<&str>, touched: bool) -> Option<Told> {
    let Effect::Changes(change) = effects::effect(tool) else {
        return None;
    };
    let arguments = serde_json::from_str::<Map<String, Value>>(arguments).ok();
    let rest = arguments
        .as_ref()
        .and_then(|arguments| filled(change.rest, arguments))
        .unwrap_or_default();
    let task = key
        .map(str::to_string)
        .or_else(|| arguments.as_ref().and_then(task_argument));
    let text = match task {
        Some(task) => format!("{} {task}{rest}", change.verb),
        None if tool == "create_task" => "created a task".to_string(),
        None => format!("{}{rest}", change.verb),
    };
    let activity = if touched {
        format!("{} this task{rest}", change.verb)
    } else {
        text.clone()
    };
    Some(Told {
        text: capitalised(&text),
        activity,
        group: change.group,
        never: change.undo == Undo::Never,
    })
}

/// The call's `task` argument as written, trimmed and cut, when it says
/// anything.
fn task_argument(arguments: &Map<String, Value>) -> Option<String> {
    let task = arguments.get("task")?.as_str()?.trim();
    (!task.is_empty()).then(|| task.chars().take(MAX_TASK_CHARS).collect())
}

/// `rest` with each `{name}` filled from the arguments, or `None` when one
/// of them is missing, so a half-filled sentence is never shown.
fn filled(rest: &str, arguments: &Map<String, Value>) -> Option<String> {
    let mut out = String::new();
    let mut remaining = rest;
    while let Some(open) = remaining.find('{') {
        let close = open + remaining[open..].find('}')?;
        out.push_str(&remaining[..open]);
        out.push_str(&value_text(arguments.get(&remaining[open + 1..close])?)?);
        remaining = &remaining[close + 1..];
    }
    out.push_str(remaining);
    Some(out)
}

/// A string as written, another scalar by its JSON text, cut to 80
/// characters. Null, arrays and objects say nothing a sentence can hold.
fn value_text(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Bool(_) | Value::Number(_) => value.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => return None,
    };
    Some(text.chars().take(MAX_VALUE_CHARS).collect())
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
