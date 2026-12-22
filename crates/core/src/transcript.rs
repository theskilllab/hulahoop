//! A readable transcript of a run, rebuilt from the adapter's JSONL stream.
//!
//! The two harnesses speak different dialects. Claude Code's `stream-json`
//! writes one `assistant` record per content block (and may repeat a snapshot
//! of the same message), answers tool calls in `user` records carrying
//! `tool_result` blocks, and closes with a `result` record. pi's `--mode json`
//! streams deltas in `message_update`, but every message also arrives whole in
//! `message_end`, with tool output as a `toolResult` message; `agent_end`
//! closes the run.
//!
//! Both are folded into one small vocabulary so a client can render a run
//! without knowing which harness produced it. Deltas are ignored on purpose:
//! a finished message is the unit people read, and repeating the same text at
//! every keystroke would make a live view jitter.
//!
//! The task message Hulahoop sent can be handed to the parser with
//! [`Parser::sent`]. It then opens the transcript as the `prompt` entry, and a
//! harness that echoes it back (pi does) is not shown saying it a second time.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Tool inputs and outputs can be whole files. A transcript is for reading, so
/// anything longer than this is cut and marked.
pub const MAX_FIELD_CHARS: usize = 4000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    /// One of `prompt`, `thinking`, `text`, `tool_call`, `tool_result`,
    /// `error`, `done`.
    pub kind: String,
    pub text: String,
    pub tool: Option<String>,
    /// Tool arguments, as compact JSON.
    pub input: Option<String>,
    pub output: Option<String>,
    pub tool_id: Option<String>,
    pub is_error: bool,
}

impl Entry {
    fn new(kind: &str, text: impl Into<String>) -> Self {
        Self {
            kind: kind.to_owned(),
            text: clip(&text.into()),
            tool: None,
            input: None,
            output: None,
            tool_id: None,
            is_error: false,
        }
    }
}

/// Reads a stream line by line. It keeps a little state, because Claude
/// repeats snapshots and names a tool only on the call, never on its result.
#[derive(Debug, Default)]
pub struct Parser {
    seen: HashSet<String>,
    tool_names: HashMap<String, String>,
    /// The recorded task message, trimmed and clipped as its entry shows it.
    sent: Option<String>,
    /// Whether the stream has produced anything other than a prompt.
    spoke: bool,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// The task message Hulahoop sent, recorded by the runner. Returns the
    /// `prompt` entry for it. A blank message records nothing, and a second
    /// call returns nothing.
    pub fn sent(&mut self, message: &str) -> Vec<Entry> {
        if self.sent.is_some() || message.trim().is_empty() {
            return Vec::new();
        }
        let entry = Entry::new("prompt", message);
        self.sent = Some(clip(message.trim()).trim().to_owned());
        vec![entry]
    }

    /// The entries one stdout line contributes. Blank lines contribute
    /// nothing; a line that is not JSON is plain output from the harness and
    /// is shown as text so nothing the agent printed disappears. Once a task
    /// message was recorded, the harness's echo of it is left out.
    pub fn push(&mut self, line: &str) -> Vec<Entry> {
        let entries = self.entries(line);
        if self.sent.is_none() {
            return entries;
        }
        entries
            .into_iter()
            .filter(|entry| self.keep(entry))
            .collect()
    }

    /// Whether an entry stays once a task message was recorded: a prompt
    /// before anything else the stream said, or one repeating the recorded
    /// message, is the harness's echo of it.
    fn keep(&mut self, entry: &Entry) -> bool {
        if entry.kind != "prompt" {
            self.spoke = true;
            return true;
        }
        self.spoke && self.sent.as_deref() != Some(entry.text.trim())
    }

    fn entries(&mut self, line: &str) -> Vec<Entry> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return vec![Entry::new("text", line)];
        };
        match event.get("type").and_then(Value::as_str) {
            // Claude Code.
            Some("assistant") => self.claude_assistant(&event),
            Some("user") => self.claude_user(&event),
            Some("result") => claude_result(&event),
            // pi.
            Some("message_end") => self.pi_message(&event),
            Some("agent_end") => vec![Entry::new("done", "")],
            Some("error") => vec![Entry::new("error", error_text(&event))],
            _ => Vec::new(),
        }
    }

    fn claude_assistant(&mut self, event: &Value) -> Vec<Entry> {
        let Some(message) = event.get("message") else {
            return Vec::new();
        };
        let id = message.get("id").and_then(Value::as_str).unwrap_or("");
        let mut entries = Vec::new();
        for block in blocks(message) {
            // A repeated snapshot carries the blocks already shown, so a block
            // is keyed by its message and content and shown once.
            let key = format!("{id}:{block}");
            if !id.is_empty() && !self.seen.insert(key) {
                continue;
            }
            if let Some(entry) = self.assistant_block(block) {
                entries.push(entry);
            }
        }
        entries
    }

    fn claude_user(&mut self, event: &Value) -> Vec<Entry> {
        let Some(message) = event.get("message") else {
            return Vec::new();
        };
        if let Some(text) = message.get("content").and_then(Value::as_str) {
            return vec![Entry::new("prompt", text)];
        }
        let mut entries = Vec::new();
        for block in blocks(message) {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_result") => {
                    let id = block.get("tool_use_id").and_then(Value::as_str);
                    let is_error = block
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    entries.push(self.tool_result(
                        id,
                        None,
                        &content_text(block.get("content")),
                        is_error,
                    ));
                }
                Some("text") => {
                    entries.push(Entry::new("prompt", str_field(block, "text")));
                }
                _ => {}
            }
        }
        entries
    }

    fn pi_message(&mut self, event: &Value) -> Vec<Entry> {
        let Some(message) = event.get("message") else {
            return Vec::new();
        };
        match message.get("role").and_then(Value::as_str) {
            Some("user") => {
                let text = content_text(message.get("content"));
                if text.is_empty() {
                    Vec::new()
                } else {
                    vec![Entry::new("prompt", text)]
                }
            }
            Some("assistant") => {
                let mut entries: Vec<Entry> = blocks(message)
                    .filter_map(|block| self.assistant_block(block))
                    .collect();
                if message.get("stopReason").and_then(Value::as_str) == Some("error") {
                    let text = message
                        .get("errorMessage")
                        .and_then(Value::as_str)
                        .unwrap_or("the model returned an error");
                    entries.push(Entry::new("error", text));
                }
                entries
            }
            Some("toolResult") => {
                let id = message.get("toolCallId").and_then(Value::as_str);
                let name = message.get("toolName").and_then(Value::as_str);
                let is_error = message
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                vec![self.tool_result(id, name, &content_text(message.get("content")), is_error)]
            }
            _ => Vec::new(),
        }
    }

    /// One block of an assistant message, in either dialect.
    fn assistant_block(&mut self, block: &Value) -> Option<Entry> {
        match block.get("type").and_then(Value::as_str)? {
            "text" => {
                let text = str_field(block, "text");
                (!text.trim().is_empty()).then(|| Entry::new("text", text))
            }
            "thinking" => {
                let text = str_field(block, "thinking");
                (!text.trim().is_empty()).then(|| Entry::new("thinking", text))
            }
            "tool_use" | "toolCall" => {
                let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                let id = block.get("id").and_then(Value::as_str);
                let input = block.get("input").or_else(|| block.get("arguments"));
                if let Some(id) = id {
                    self.tool_names.insert(id.to_owned(), name.to_owned());
                }
                let mut entry = Entry::new("tool_call", "");
                entry.tool = Some(name.to_owned());
                entry.tool_id = id.map(str::to_owned);
                entry.input = input.map(|input| clip(&input.to_string()));
                Some(entry)
            }
            _ => None,
        }
    }

    fn tool_result(
        &self,
        id: Option<&str>,
        name: Option<&str>,
        output: &str,
        is_error: bool,
    ) -> Entry {
        let mut entry = Entry::new("tool_result", "");
        entry.tool_id = id.map(str::to_owned);
        entry.tool = name
            .map(str::to_owned)
            .or_else(|| id.and_then(|id| self.tool_names.get(id).cloned()));
        entry.output = Some(clip(output));
        entry.is_error = is_error;
        entry
    }
}

/// Parse a whole stream at once.
pub fn parse(stream: &str) -> Vec<Entry> {
    let mut parser = Parser::new();
    stream.lines().flat_map(|line| parser.push(line)).collect()
}

fn claude_result(event: &Value) -> Vec<Entry> {
    let is_error = event
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || event
            .get("subtype")
            .and_then(Value::as_str)
            .is_some_and(|subtype| subtype.starts_with("error"));
    let text = event.get("result").and_then(Value::as_str).unwrap_or("");
    if is_error {
        let text = if text.is_empty() {
            error_text(event)
        } else {
            text.to_owned()
        };
        vec![Entry::new("error", text)]
    } else {
        vec![Entry::new("done", text)]
    }
}

fn blocks(message: &Value) -> impl Iterator<Item = &Value> {
    message
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Content is either a string or a list of blocks; only text is kept.
fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn str_field(block: &Value, key: &str) -> String {
    block
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn error_text(event: &Value) -> String {
    for key in ["error", "message", "subtype"] {
        match event.get(key) {
            Some(Value::String(text)) => return text.clone(),
            Some(Value::Object(object)) => {
                if let Some(text) = object.get("message").and_then(Value::as_str) {
                    return text.to_owned();
                }
            }
            _ => {}
        }
    }
    "the agent reported an error".to_owned()
}

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_FIELD_CHARS {
        return text.to_owned();
    }
    let cut: String = text.chars().take(MAX_FIELD_CHARS).collect();
    format!("{cut}\n[truncated]")
}

#[cfg(test)]
mod tests;
