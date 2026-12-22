use super::*;

fn kinds(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.kind.as_str()).collect()
}

#[test]
fn claude_stream_json_reads_as_a_conversation() {
    let stream = [
            r#"{"type":"system","subtype":"init","session_id":"fixture"}"#,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"thinking","thinking":"Look at calc.py first."}]}}"#,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Reading the file."}]}}"#,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"calc.py"}}]}}"#,
            // A repeated snapshot of the same message adds nothing new.
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Reading the file."}]}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"def add(a, b): ..."}]}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":[{"type":"text","text":"no such file"}],"is_error":true}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Added mul."}"#,
        ]
        .join("\n");
    let entries = parse(&stream);
    assert_eq!(
        kinds(&entries),
        vec![
            "thinking",
            "text",
            "tool_call",
            "tool_result",
            "tool_result",
            "done"
        ]
    );
    assert_eq!(entries[2].tool.as_deref(), Some("Read"));
    assert_eq!(
        entries[2].input.as_deref(),
        Some(r#"{"file_path":"calc.py"}"#)
    );
    // The result names the tool its call used.
    assert_eq!(entries[3].tool.as_deref(), Some("Read"));
    assert_eq!(entries[3].output.as_deref(), Some("def add(a, b): ..."));
    assert!(entries[4].is_error);
    assert_eq!(entries[5].text, "Added mul.");
}

#[test]
fn claude_error_result_is_an_error() {
    let entries = parse(r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#);
    assert_eq!(kinds(&entries), vec!["error"]);
    assert_eq!(entries[0].text, "error_max_turns");
}

#[test]
fn pi_json_mode_reads_whole_messages_and_skips_deltas() {
    let stream = [
            r#"{"type":"agent_start"}"#,
            r#"{"type":"message_end","message":{"role":"user","content":[{"type":"text","text":"Read input.json first."}]}}"#,
            r#"{"type":"message_update","message":{"role":"assistant"},"assistantMessageEvent":{"type":"text_delta","delta":"Read"}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"thinking","thinking":"Plan the change."},{"type":"text","text":"Running the tests."},{"type":"toolCall","id":"c1","name":"bash","arguments":{"command":"just test"}}],"usage":{"input":10,"output":4}}}"#,
            r#"{"type":"tool_execution_end","toolCallId":"c1","toolName":"bash","result":{"content":[{"type":"text","text":"ok"}]}}"#,
            r#"{"type":"message_end","message":{"role":"toolResult","toolCallId":"c1","toolName":"bash","content":[{"type":"text","text":"2 passed"}],"isError":false}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"rate limited"}}"#,
            r#"{"type":"agent_end"}"#,
        ]
        .join("\n");
    let entries = parse(&stream);
    assert_eq!(
        kinds(&entries),
        vec![
            "prompt",
            "thinking",
            "text",
            "tool_call",
            "tool_result",
            "error",
            "done"
        ]
    );
    assert_eq!(entries[0].text, "Read input.json first.");
    assert_eq!(entries[3].tool.as_deref(), Some("bash"));
    assert_eq!(entries[3].tool_id.as_deref(), Some("c1"));
    assert_eq!(
        entries[3].input.as_deref(),
        Some(r#"{"command":"just test"}"#)
    );
    assert_eq!(entries[4].output.as_deref(), Some("2 passed"));
    assert_eq!(entries[5].text, "rate limited");
}

#[test]
fn plain_output_is_kept_and_long_fields_are_cut() {
    let mut parser = Parser::new();
    assert_eq!(kinds(&parser.push("warming up")), vec!["text"]);
    assert!(parser.push("   ").is_empty());
    let long = "z".repeat(MAX_FIELD_CHARS + 10);
    let line = serde_json::json!({
        "type": "message_end",
        "message": {"role": "toolResult", "toolCallId": "x", "content": long},
    })
    .to_string();
    let entries = parser.push(&line);
    assert!(entries[0].output.as_ref().unwrap().ends_with("[truncated]"));
}

const SENT: &str = "You are Architect for one task.\n\nRead /runs/r1/input.json first.";

fn claude_stream() -> Vec<&'static str> {
    vec![
        r#"{"type":"system","subtype":"init","session_id":"fixture"}"#,
        r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"calc.py"}}]}}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"def add(a, b): ..."}]}}"#,
        r#"{"type":"result","subtype":"success","is_error":false,"result":"Added mul."}"#,
    ]
}

fn pi_echo(text: &str) -> String {
    serde_json::json!({
        "type": "message_end",
        "message": {"role": "user", "content": [{"type": "text", "text": text}]},
    })
    .to_string()
}

fn pi_answer(text: &str) -> String {
    serde_json::json!({
        "type": "message_end",
        "message": {"role": "assistant", "content": [{"type": "text", "text": text}]},
    })
    .to_string()
}

fn prompts(entries: &[Entry]) -> usize {
    entries
        .iter()
        .filter(|entry| entry.kind == "prompt")
        .count()
}

#[test]
fn a_claude_run_with_a_recorded_message_begins_with_the_task_prompt() {
    let mut parser = Parser::new();
    let mut entries = parser.sent(SENT);
    for line in claude_stream() {
        entries.extend(parser.push(line));
    }
    assert_eq!(
        kinds(&entries),
        vec!["prompt", "tool_call", "tool_result", "done"]
    );
    assert_eq!(entries[0].text, SENT);
    // The rest is what the stream alone gives today.
    assert_eq!(entries[1..].to_vec(), parse(&claude_stream().join("\n")));
}

#[test]
fn a_pi_run_that_echoes_the_recorded_message_shows_it_once() {
    let mut parser = Parser::new();
    let mut entries = parser.sent(SENT);
    for line in [
        r#"{"type":"agent_start"}"#.to_string(),
        pi_echo(SENT),
        pi_answer("Reading the input."),
        r#"{"type":"agent_end"}"#.to_string(),
    ] {
        entries.extend(parser.push(&line));
    }
    assert_eq!(kinds(&entries), vec!["prompt", "text", "done"]);
    assert_eq!(entries[0].text, SENT);
}

#[test]
fn a_pi_echo_after_stray_startup_output_is_still_shown_once() {
    let mut parser = Parser::new();
    let mut entries = parser.sent(SENT);
    for line in [
        "warming up".to_string(),
        pi_echo(SENT),
        pi_answer("Reading the input."),
    ] {
        entries.extend(parser.push(&line));
    }
    assert_eq!(prompts(&entries), 1, "{entries:?}");
    assert_eq!(kinds(&entries), vec!["prompt", "text", "text"]);
    assert_eq!(entries[0].text, SENT);
    assert_eq!(entries[1].text, "warming up");
}

#[test]
fn the_echo_is_dropped_even_when_the_recorded_message_has_surrounding_whitespace() {
    let mut parser = Parser::new();
    let recorded = format!("  {SENT}\n\n");
    let mut entries = parser.sent(&recorded);
    // Stray output first, so only the text comparison can drop the echo.
    entries.extend(parser.push("warming up"));
    entries.extend(parser.push(&pi_echo(SENT)));
    entries.extend(parser.push(&pi_answer("ok")));
    assert_eq!(kinds(&entries), vec!["prompt", "text", "text"]);
}

#[test]
fn a_later_different_prompt_from_the_stream_is_kept() {
    let mut parser = Parser::new();
    let mut entries = parser.sent(SENT);
    for line in [
        pi_echo(SENT),
        pi_answer("Done with the first part."),
        pi_echo("Now also update the docs."),
    ] {
        entries.extend(parser.push(&line));
    }
    assert_eq!(kinds(&entries), vec!["prompt", "text", "prompt"]);
    assert_eq!(entries[0].text, SENT);
    assert_eq!(entries[2].text, "Now also update the docs.");
}

#[test]
fn without_a_recorded_message_the_stream_is_read_as_before() {
    // An older run: no `sent`, so Claude shows no prompt and Pi shows its echo.
    let mut parser = Parser::new();
    let claude: Vec<Entry> = claude_stream()
        .into_iter()
        .flat_map(|line| parser.push(line))
        .collect();
    assert_eq!(prompts(&claude), 0);
    assert_eq!(kinds(&claude), vec!["tool_call", "tool_result", "done"]);

    let mut parser = Parser::new();
    let mut pi = parser.push(&pi_echo(SENT));
    pi.extend(parser.push(&pi_answer("ok")));
    assert_eq!(kinds(&pi), vec!["prompt", "text"]);
    assert_eq!(pi[0].text, SENT);
}

#[test]
fn a_blank_message_records_nothing_and_a_second_one_is_ignored() {
    let mut parser = Parser::new();
    assert!(parser.sent("").is_empty());
    assert!(parser.sent("   \n").is_empty());
    // Nothing was recorded, so the echo is still the prompt.
    assert_eq!(kinds(&parser.push(&pi_echo(SENT))), vec!["prompt"]);

    let mut parser = Parser::new();
    assert_eq!(kinds(&parser.sent(SENT)), vec!["prompt"]);
    assert!(parser.sent(SENT).is_empty());
    assert!(parser.sent("something else").is_empty());
}
