//! Which message closes a turn. Nothing is read out of it: a turn's
//! verdict, question, commit title and notes come only from its tool
//! calls. The closing message is the longest one said after the last
//! tool call that did work (calls that only record a result do not
//! count), so a handover written before `record_verdict` and a short
//! "Recorded." or stale monitor reply after it still close the turn.
use super::Transcript;
use serde_json::json;

fn feed(transcript: &mut Transcript, value: serde_json::Value) {
    transcript.feed(&value.to_string());
}

fn say(transcript: &mut Transcript, text: &str) {
    feed(
        transcript,
        json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":text}]}}),
    );
}

fn result(transcript: &mut Transcript, text: &str) {
    feed(
        transcript,
        json!({"type":"result","subtype":"success","result":text}),
    );
}

/// One Claude Code tool call named `name`, and its answer.
fn call(transcript: &mut Transcript, id: &str, name: &str) {
    feed(
        transcript,
        json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":id,"name":name,"input":{}}]}}),
    );
    feed(
        transcript,
        json!({"type":"user","message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":id,"content":"ok"}]}}),
    );
}

fn tool(transcript: &mut Transcript, id: &str) {
    call(transcript, id, "Bash");
}

fn handover() -> String {
    format!(
        "## Overview\n{}",
        "Did the work and ran the suite. ".repeat(100)
    )
}

/// HUL-8 attempt 14: tool calls, the handover, then two short replies to
/// stale monitors. Claude Code also echoes each closing message in a
/// `result` event.
#[test]
fn a_handover_survives_stale_monitor_replies() {
    let mut t = Transcript::default();
    say(&mut t, "Starting.");
    tool(&mut t, "t1");
    tool(&mut t, "t2");
    let report = handover();
    say(&mut t, &report);
    result(&mut t, &report);
    let stale1 = "That is the last stale monitor timing out.";
    say(&mut t, stale1);
    result(&mut t, stale1);
    let stale2 = "Another stale monitor; nothing changed.";
    say(&mut t, stale2);
    result(&mut t, stale2);
    assert_eq!(t.final_text(), report);
}

/// The handover, then the calls that record the turn's result, then a
/// short acknowledgement: the handover closes the turn.
#[test]
fn a_handover_before_the_result_calls_closes_the_turn() {
    let mut t = Transcript::default();
    tool(&mut t, "t1");
    let report = handover();
    say(&mut t, &report);
    call(&mut t, "t2", "mcp__hulahoop__name_commit");
    call(&mut t, "t3", "mcp__hulahoop__save_note");
    call(&mut t, "t4", "mcp__hulahoop__record_verdict");
    say(&mut t, "Recorded.");
    result(&mut t, "Recorded.");
    assert_eq!(t.final_text(), report);
}

/// A question recorded through the tool after the explanation: the
/// explanation is the closing message.
#[test]
fn an_explanation_before_an_asked_question_closes_the_turn() {
    let mut t = Transcript::default();
    tool(&mut t, "t1");
    let report = "Two stores would work; the choice changes the schema. ".repeat(5);
    say(&mut t, &report);
    call(&mut t, "t2", "mcp__hulahoop__ask_question");
    say(&mut t, "Asked.");
    assert_eq!(t.final_text(), report);
}

/// What was said before the last tool call that did work is not the
/// closing message, however long.
#[test]
fn messages_before_the_last_work_call_are_not_the_closing_one() {
    let mut t = Transcript::default();
    tool(&mut t, "t1");
    say(
        &mut t,
        &"An early, long thought about the plan. ".repeat(20),
    );
    tool(&mut t, "t2");
    say(&mut t, "Real report.");
    assert_eq!(t.final_text(), "Real report.");
}

/// Of two messages after the last work call, the longer closes the turn;
/// on a tie, the later.
#[test]
fn the_longest_message_after_the_work_closes_the_turn() {
    let mut t = Transcript::default();
    tool(&mut t, "t1");
    say(&mut t, "First words.");
    say(&mut t, "Last words!!");
    assert_eq!(t.final_text(), "Last words!!");
    let mut t = Transcript::default();
    tool(&mut t, "t1");
    say(&mut t, "A longer first message.");
    say(&mut t, "Short.");
    assert_eq!(t.final_text(), "A longer first message.");
}

/// A turn that made no tool call at all is closed by its longest message.
#[test]
fn without_any_tool_call_the_longest_message_closes_the_turn() {
    let mut t = Transcript::default();
    say(&mut t, "Hello.");
    say(&mut t, "The whole answer, in a few sentences.");
    say(&mut t, "Bye.");
    assert_eq!(t.final_text(), "The whole answer, in a few sentences.");
}

/// A harness that prints plain text is closed by its last line.
#[test]
fn plain_text_output_is_closed_by_its_last_line() {
    let mut t = Transcript::default();
    t.feed("working");
    t.feed("finished the work");
    assert_eq!(t.final_text(), "finished the work");
}

/// One Pi tool call named `name`, as its start and end events.
fn pi_tool(transcript: &mut Transcript, id: &str, name: &str) {
    for kind in ["tool_execution_start", "tool_execution_end"] {
        feed(
            transcript,
            json!({"type":kind,"toolCallId":id,"toolName":name}),
        );
    }
}

/// Pi reports tool use as `tool_execution_*` events named by `toolName`,
/// and replays the whole conversation in `agent_end`. Its result calls do
/// not count as work either.
#[test]
fn pi_tool_events_mark_the_handover() {
    let mut t = Transcript::default();
    let text = |text: &str| json!({"role":"assistant","content":[{"type":"text","text":text}]});
    let early = text(&"Early and long. ".repeat(20));
    let report = text("Report: what changed and why.");
    let ack = text("Recorded.");
    feed(&mut t, json!({"type":"message_end","message":early}));
    pi_tool(&mut t, "c1", "bash");
    feed(&mut t, json!({"type":"message_end","message":report}));
    pi_tool(&mut t, "c2", "hulahoop_record_verdict");
    feed(&mut t, json!({"type":"message_end","message":ack}));
    feed(
        &mut t,
        json!({"type":"agent_end","messages":[early, report, ack]}),
    );
    assert_eq!(t.final_text(), "Report: what changed and why.");
}

/// A closing message that names a marker in a sentence is only text: it
/// is shown whole and decides nothing.
#[test]
fn a_closing_message_that_names_a_marker_is_only_text() {
    let mut t = Transcript::default();
    tool(&mut t, "t1");
    let report =
        "I would normally write HULAHOOP_VERDICT: pass here.\n\nHULAHOOP_QUESTION: which one?";
    say(&mut t, report);
    assert_eq!(t.final_text(), report);
}

/// Claude Code writes one record per block and repeats snapshots; a
/// repeated pre-tool message does not move into the closing messages.
#[test]
fn repeated_snapshots_do_not_cross_the_tool_boundary() {
    let mut t = Transcript::default();
    let early = "Early thoughts, at some length. ".repeat(10);
    say(&mut t, &early);
    tool(&mut t, "t1");
    say(&mut t, &early);
    say(&mut t, "Report.");
    assert_eq!(t.final_text(), "Report.");
}

/// The first message the agent said is what a turn started by a comment
/// sends as its first words; an echo of the prompt is not it, and a harness
/// that prints only plain lines has none.
#[test]
fn first_text_is_the_first_kept_message() {
    let mut transcript = Transcript {
        forbidden: vec!["the prompt".into()],
        ..Transcript::default()
    };
    assert_eq!(transcript.first_text(), None);
    transcript.feed("plain output");
    assert_eq!(
        transcript.first_text(),
        None,
        "plain lines are not kept text"
    );
    say(&mut transcript, "the prompt");
    assert_eq!(transcript.first_text(), None, "an echo is not kept");
    say(&mut transcript, "I will start with the export.");
    say(&mut transcript, "Done.");
    assert_eq!(
        transcript.first_text(),
        Some("I will start with the export.")
    );
}
