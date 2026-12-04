//! Reading what an agent wrote: its closing message, the work it did, and the
//! completion sent to the server.

use super::*;

#[derive(Default)]
pub(super) struct Transcript {
    /// Our own words, so an echo of the prompt is never read as an answer.
    pub(super) forbidden: Vec<String>,
    pub(super) texts: Vec<String>,
    /// How many of `texts` were said before the agent's last tool call that
    /// did work.
    pub(super) before_last_tool: usize,
    /// Lines the adapter printed as plain text, for a harness whose output
    /// is not JSON.
    pub(super) plain: Vec<String>,
}

/// The tools that only record how a turn ends. Calling them is not work, so
/// a handover written before them still closes the turn.
pub(super) const RESULT_TOOLS: [&str; 4] =
    ["record_verdict", "ask_question", "name_commit", "save_note"];

/// Whether a tool call named `name` did work, rather than record the turn's
/// result. Harnesses prefix MCP tools with their server's name.
pub(super) fn is_work_tool(name: &str) -> bool {
    !RESULT_TOOLS.iter().any(|tool| name.ends_with(tool))
}

impl Transcript {
    /// Store a message unless it is an echo of our own prompt.
    pub(super) fn keep(&mut self, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        if self
            .forbidden
            .iter()
            .any(|needle| !needle.is_empty() && trimmed.contains(needle.trim()))
        {
            return;
        }
        // Claude Code repeats snapshots of a message; keep it once, where it
        // was first said.
        if self.texts.contains(&text) {
            return;
        }
        self.texts.push(text);
    }

    fn mark_tool_call(&mut self) {
        self.before_last_tool = self.texts.len();
    }

    /// What the agent said after its last tool call that did work.
    fn closing(&self) -> &[String] {
        &self.texts[self.before_last_tool.min(self.texts.len())..]
    }

    pub(super) fn feed(&mut self, line: &str) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        if !trimmed.starts_with('{') {
            self.plain.push(trimmed.to_string());
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            return;
        };
        let kind = value["type"].as_str().unwrap_or_default();

        // pi: `message_end` carries the assistant message; `agent_end` carries the
        // whole conversation. claude: `assistant`/`result`.
        match kind {
            // A Pi tool result is what the tool read, not what the agent said.
            "message_end" if !is_assistant(&value["message"]) => {}
            "tool_execution_start" | "tool_execution_end" => {
                if is_work_tool(value["toolName"].as_str().unwrap_or_default()) {
                    self.mark_tool_call();
                }
            }
            "message_end" | "assistant" | "result" => {
                if collect_work_tool_use(&value["message"]) {
                    self.mark_tool_call();
                }
                if let Some(text) = collect_text(&value["message"]) {
                    self.keep(text);
                }
                if let Some(text) = value["result"].as_str() {
                    self.keep(text.to_string());
                }
            }
            "agent_end" => {
                if let Some(messages) = value["messages"].as_array() {
                    for message in messages {
                        if message["role"].as_str() == Some("assistant") {
                            if let Some(text) = collect_text(message) {
                                self.keep(text);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// The handover: the longest message said after the agent's last tool
    /// call that did work, the later one on a tie. A short "Recorded." after
    /// the result calls, or a reply to a stale monitor, is not it. Without
    /// such a message, the last message; without any, the last plain line.
    /// This only chooses what people are shown; nothing is read out of it.
    pub(super) fn final_text(&self) -> String {
        self.closing()
            .iter()
            .max_by_key(|text| text.chars().count())
            .or_else(|| self.texts.last())
            .cloned()
            .or_else(|| self.plain.last().cloned())
            .unwrap_or_default()
    }

    /// Everything the agent said, messages then plain lines.
    pub(super) fn haystack(&self) -> String {
        let mut all = self.texts.clone();
        all.extend(self.plain.iter().cloned());
        all.join("\n")
    }
}

/// Whether a message is the agent's own; one with no role is taken as such.
fn is_assistant(message: &Value) -> bool {
    message["role"]
        .as_str()
        .is_none_or(|role| role == "assistant")
}

/// Whether the message calls a tool that does work: Claude Code's `tool_use`
/// and Pi's `toolCall` blocks, named by `name`.
pub(super) fn collect_work_tool_use(message: &Value) -> bool {
    message["content"].as_array().is_some_and(|parts| {
        parts.iter().any(|part| {
            matches!(part["type"].as_str(), Some("tool_use" | "toolCall"))
                && is_work_tool(part["name"].as_str().unwrap_or_default())
        })
    })
}

pub(super) fn collect_text(message: &Value) -> Option<String> {
    match &message["content"] {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let joined = items
                .iter()
                .filter_map(|item| {
                    if item["type"].as_str() == Some("text") {
                        item["text"].as_str().map(str::to_string)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            (!joined.is_empty()).then_some(joined)
        }
        Value::Null => message["text"].as_str().map(str::to_string),
        _ => None,
    }
}

/// Write the agent's skills into the checkout, where the harness can open the one
/// its description calls for.
///
/// They live under `.hulahoop/`, which every repository the loop works in ignores:
/// a file the agent was given to read is not part of the change it is making, so it
/// must not show up in the diff, in the commit, or in a review.
/// What the server reports for a run's end, from how the agent process ended.
pub(super) fn run_status(outcome: &Outcome) -> &'static str {
    if outcome.timed_out {
        "timed_out"
    } else if outcome.exit_code == Some(0) && outcome.error.is_none() {
        "succeeded"
    } else {
        "failed"
    }
}

/// A cut applied to one field of a completion.
type Trim = fn(&str, usize) -> String;

/// The text fields of a completion, cut to the core limits: the start of a
/// closing message or question, the end of an error or transcript. The plan
/// and diff get room of their own; the diff is cut at a file boundary.
pub(super) fn trim_completion(mut completion: Value) -> Value {
    use hulahoop_core::{
        cap_patch, trim_tail, trim_text, COMPLETION_DIFF_LIMIT, COMPLETION_PATHS_LIMIT,
        COMPLETION_PLAN_LIMIT, COMPLETION_TEXT_LIMIT,
    };
    let fields: [(&str, Trim, usize); 5] = [
        ("body", trim_text, COMPLETION_TEXT_LIMIT),
        ("plan", trim_text, COMPLETION_PLAN_LIMIT),
        ("diff", cap_patch, COMPLETION_DIFF_LIMIT),
        ("error", trim_tail, COMPLETION_TEXT_LIMIT),
        ("transcript", trim_tail, COMPLETION_TEXT_LIMIT),
    ];
    for (field, trim, limit) in fields {
        if let Some(text) = completion[field].as_str() {
            completion[field] = Value::String(trim(text, limit));
        }
    }
    if let Some(paths) = completion["changed_paths"].as_array_mut() {
        paths.truncate(COMPLETION_PATHS_LIMIT);
    }
    completion
}

/// How much of the closing message a minimal completion keeps.
pub(super) const MINIMAL_BODY_CHARS: usize = 2000;

/// How many changed paths a minimal completion keeps.
pub(super) const MINIMAL_PATHS: usize = 200;

/// What a completion keeps when the full one was refused as too large: the
/// status, whether the turn was reminded, the commit and the metering, with no diff and no
/// plan, and a note saying the rest was dropped.
pub(super) fn minimal_completion(completion: &Value) -> Value {
    let mut minimal = completion.clone();
    let object = minimal.as_object_mut().expect("a completion is an object");
    object.remove("transcript");
    object.insert("diff".into(), json!(""));
    object.insert("plan".into(), Value::Null);
    if let Some(paths) = object
        .get_mut("changed_paths")
        .and_then(Value::as_array_mut)
    {
        paths.truncate(MINIMAL_PATHS);
    }
    let original = completion["body"].as_str().unwrap_or_default();
    let kept: String = original.chars().take(MINIMAL_BODY_CHARS).collect();
    object.insert(
        "body".into(),
        json!(format!(
            "[the rest of this completion was dropped: the server refused it as too large]\n\n{kept}"
        )),
    );
    if let Some(text) = completion["error"].as_str() {
        object.insert(
            "error".into(),
            json!(hulahoop_core::trim_tail(text, MINIMAL_BODY_CHARS)),
        );
    }
    minimal
}

/// The last lines of the agent's stream, for the server to diagnose a turn
/// that said nothing.
pub(super) fn transcript_tail(outcome: &Outcome) -> String {
    outcome
        .lines
        .iter()
        .rev()
        .take(40)
        .rev()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
}
