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
//! `agent.jsonl` the runner wrote, numbered by line. The stream is parsed from
//! its start on every call: the parser pairs tool results with the calls that
//! made them, and a page that started mid-stream would lose those names.

use anyhow::Result;
use hulahoop_core::transcript::Parser;
use serde_json::Value;

use crate::engine::Engine;
use crate::model::Run;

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
        let events: Vec<(i64, String, String)> = sqlx::query_as(
            "select seq, kind, payload from run_events \
             where run_id = ? and kind in ('prompt', 'stdout') order by seq",
        )
        .bind(run.id)
        .fetch_all(&self.db.pool)
        .await?;
        let lines = if events.is_empty() && !live {
            let path = std::path::Path::new(&run.artifact_dir).join("agent.jsonl");
            let text = tokio::fs::read_to_string(&path).await.unwrap_or_default();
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
mod tests {
    use super::*;

    const SENT: &str = "You are Developer for one task.\n\nRead /runs/r1/input.json first.";

    fn stdout(seq: i64, line: &str) -> (i64, Line) {
        (seq, Line::Stdout(line.to_string()))
    }

    fn claude_lines(from: i64) -> Vec<(i64, Line)> {
        vec![
            stdout(
                from,
                r#"{"type":"system","subtype":"init","session_id":"fixture"}"#,
            ),
            stdout(
                from + 1,
                r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
            ),
            stdout(
                from + 2,
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"README.md"}]}}"#,
            ),
        ]
    }

    fn pi_lines(from: i64) -> Vec<(i64, Line)> {
        let echo = serde_json::json!({
            "type": "message_end",
            "message": {"role": "user", "content": [{"type": "text", "text": SENT}]},
        })
        .to_string();
        vec![
            stdout(from, r#"{"type":"agent_start"}"#),
            stdout(from + 1, &echo),
            stdout(
                from + 2,
                r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"Reading."}]}}"#,
            ),
            stdout(from + 3, r#"{"type":"agent_end"}"#),
        ]
    }

    fn kinds(transcript: &Transcript) -> Vec<&str> {
        transcript
            .entries
            .iter()
            .map(|entry| entry.kind.as_str())
            .collect()
    }

    #[test]
    fn a_page_resumes_after_the_cursor_and_keeps_tool_names() {
        let lines = vec![
            stdout(
                1,
                r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
            ),
            stdout(
                3,
                r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"README.md"}]}}"#,
            ),
        ];
        let first = page(&lines, 0, true);
        assert_eq!(first.last_seq, 3);
        assert_eq!(first.entries.len(), 2);
        let rest = page(&lines, 1, true);
        assert_eq!(rest.entries.len(), 1);
        assert_eq!(rest.entries[0].kind, "tool_result");
        assert_eq!(rest.entries[0].tool.as_deref(), Some("Bash"));
        assert_eq!(page(&lines, 3, false).last_seq, 3);
    }

    #[test]
    fn a_claude_run_with_a_prompt_event_begins_with_the_task_prompt() {
        let mut lines = vec![(1, Line::Sent(SENT.to_string()))];
        lines.extend(claude_lines(2));
        let all = page(&lines, 0, false);
        assert_eq!(kinds(&all), vec!["prompt", "tool_call", "tool_result"]);
        assert_eq!(all.entries[0].seq, 1);
        assert_eq!(all.entries[0].text, SENT);
        assert_eq!(all.last_seq, 4);

        // Past the prompt's cursor it is not repeated, and tools keep their names.
        let rest = page(&lines, 1, true);
        assert_eq!(kinds(&rest), vec!["tool_call", "tool_result"]);
        assert_eq!(rest.entries[1].tool.as_deref(), Some("Bash"));
    }

    #[test]
    fn a_pi_run_with_a_prompt_event_shows_the_task_prompt_once() {
        let mut lines = vec![(1, Line::Sent(SENT.to_string()))];
        lines.extend(pi_lines(2));
        let all = page(&lines, 0, false);
        assert_eq!(kinds(&all), vec!["prompt", "text", "done"]);
        assert_eq!(all.entries[0].seq, 1);
        assert_eq!(all.entries[0].text, SENT);
    }

    #[test]
    fn an_older_run_without_a_prompt_event_reads_as_before() {
        // Claude never echoed the message, so there is no prompt.
        let claude = page(&claude_lines(1), 0, false);
        assert_eq!(kinds(&claude), vec!["tool_call", "tool_result"]);
        // Pi's echo is the prompt, at the line it came on.
        let pi = page(&pi_lines(1), 0, false);
        assert_eq!(kinds(&pi), vec!["prompt", "text", "done"]);
        assert_eq!(pi.entries[0].seq, 2);
        assert_eq!(pi.entries[0].text, SENT);
    }

    #[test]
    fn events_map_to_lines_by_kind_and_a_malformed_prompt_is_skipped() {
        let rows = vec![
            (
                1,
                "prompt".to_string(),
                r#"{"text":"You are Reviewer."}"#.to_string(),
            ),
            (
                2,
                "stdout".to_string(),
                r#"{"line":"{\"type\":\"agent_start\"}"}"#.to_string(),
            ),
            (
                3,
                "prompt".to_string(),
                r#"{"line":"not a prompt"}"#.to_string(),
            ),
            (4, "prompt".to_string(), "not json".to_string()),
            (5, "stdout".to_string(), "raw payload".to_string()),
        ];
        let lines = lines_from_events(rows);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(matches!(&lines[0], (1, Line::Sent(text)) if text == "You are Reviewer."));
        assert!(
            matches!(&lines[1], (2, Line::Stdout(line)) if line == r#"{"type":"agent_start"}"#)
        );
        assert!(matches!(&lines[2], (5, Line::Stdout(line)) if line == "raw payload"));
    }
}
