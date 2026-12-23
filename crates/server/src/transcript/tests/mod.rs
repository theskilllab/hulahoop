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
    assert!(matches!(&lines[1], (2, Line::Stdout(line)) if line == r#"{"type":"agent_start"}"#));
    assert!(matches!(&lines[2], (5, Line::Stdout(line)) if line == "raw payload"));
}
