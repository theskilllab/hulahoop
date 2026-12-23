//! A run's transcript as the desktop shows it: what the agent was asked, what
//! it thought and said, and which tools it called with what result.
//!
//! The runner records the task message it sent as a `prompt` run event before
//! the agent starts, and forwards every stdout line as a `stdout` run event
//! while the run is alive. Those events are the transcript's source and their
//! `seq` is the cursor a polling client passes back. The prompt comes from the
//! `prompt` event, not from the stream: a harness that echoes the message is
//! shown saying it once, and one that never echoes it still shows it. A run
//! with no `prompt` event reads the stream alone, as before. A run with no
//! events at all (one recorded before events existed) falls back to the
//! `agent.jsonl` the runner wrote (or its compressed copy), numbered by line.
//! An ended run's events may have moved to its folder; `RunService` reads
//! them from wherever they are. The stream is parsed from
//! its start on every call: the parser pairs tool results with the calls that
//! made them, and a page that started mid-stream would lose those names.

use anyhow::Result;
use hulahoop_core::transcript::Parser;
use serde_json::Value;

use crate::engine::Engine;
use crate::model::Run;
use crate::run_log;
use crate::services::RunService;
use std::path::Path;

/// One normalized transcript entry, tagged with the line it came from.
#[derive(Debug, Clone, PartialEq, async_graphql::SimpleObject)]
pub struct TranscriptEntry {
    pub seq: i64,
    /// `prompt`, `thinking`, `text`, `tool_call`, `tool_result`, `error` or `done`.
    pub kind: String,
    pub text: String,
    pub tool: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub tool_id: Option<String>,
    pub is_error: bool,
}

/// A page of transcript after a cursor.
#[derive(Debug, Clone, PartialEq, async_graphql::SimpleObject)]
pub struct Transcript {
    pub entries: Vec<TranscriptEntry>,
    /// Pass this back as `afterSeq` to get only what came next.
    pub last_seq: i64,
    /// Whether the run may still add lines.
    pub live: bool,
}

/// How many entries one page carries at most; a client catches up in pages.
const PAGE: usize = 500;

impl Engine {
    pub async fn run_transcript(&self, run: &Run, after_seq: i64) -> Result<Transcript> {
        let live = matches!(run.status.as_str(), "queued" | "running");
        let events = RunService::new(&self.db).transcript_events(run.id).await?;
        let lines = if events.is_empty() && !live {
            let text = run_log::read(Path::new(&run.artifact_dir)).await;
            text.lines()
                .enumerate()
                .map(|(index, line)| (index as i64 + 1, Line::Stdout(line.to_string())))
                .collect()
        } else {
            lines_from_events(events)
        };
        Ok(page(&lines, after_seq, live))
    }
}

/// One transcript source line: the task message the runner recorded, or a
/// line the agent printed.
#[derive(Debug)]
enum Line {
    Sent(String),
    Stdout(String),
}

/// Reads `(seq, kind, payload)` rows. A `stdout` payload carries its line
/// under `line` (an unexpected payload is shown raw); a `prompt` payload
/// carries the message under `text` and is skipped without one.
fn lines_from_events(rows: Vec<(i64, String, String)>) -> Vec<(i64, Line)> {
    rows.into_iter()
        .filter_map(|(seq, kind, payload)| {
            let field = |name: &str| {
                serde_json::from_str::<Value>(&payload)
                    .ok()
                    .and_then(|value| value.get(name).and_then(Value::as_str).map(str::to_owned))
            };
            let line = match kind.as_str() {
                "prompt" => Line::Sent(field("text")?),
                _ => Line::Stdout(field("line").unwrap_or(payload)),
            };
            Some((seq, line))
        })
        .collect()
}

/// Parse every line, keep the entries after the cursor, and stop at a page.
fn page(lines: &[(i64, Line)], after_seq: i64, live: bool) -> Transcript {
    let mut parser = Parser::new();
    let mut entries = Vec::new();
    let mut last_seq = after_seq;
    for (seq, line) in lines {
        let parsed = match line {
            Line::Sent(text) => parser.sent(text),
            Line::Stdout(line) => parser.push(line),
        };
        if *seq <= after_seq {
            continue;
        }
        if entries.len() >= PAGE {
            break;
        }
        last_seq = *seq;
        entries.extend(parsed.into_iter().map(|entry| TranscriptEntry {
            seq: *seq,
            kind: entry.kind,
            text: entry.text,
            tool: entry.tool,
            input: entry.input,
            output: entry.output,
            tool_id: entry.tool_id,
            is_error: entry.is_error,
        }));
    }
    Transcript {
        entries,
        last_seq,
        live,
    }
}

#[cfg(test)]
mod tests;
