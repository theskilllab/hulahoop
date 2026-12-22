use super::{metrics, totals};

/// HUL-8 attempt 14: a session woken four more times after it reported.
/// Each `result` counts its own segment in `usage` and the whole session
/// in `modelUsage` and `total_cost_usd`.
#[test]
fn claude_tokens_are_the_sessions_not_the_last_segments() {
    let got = metrics(concat!(
        r#"{"type":"result","usage":{"input_tokens":38,"output_tokens":7977,"cache_read_input_tokens":829546,"cache_creation_input_tokens":40949},"total_cost_usd":0.3266,"modelUsage":{"claude-sonnet-5-5":{"inputTokens":38,"outputTokens":7977,"cacheReadInputTokens":829546,"cacheCreationInputTokens":40949,"costUSD":0.3266}}}"#,
        "\n",
        r#"{"type":"result","usage":{"input_tokens":18,"output_tokens":1582,"cache_read_input_tokens":462461,"cache_creation_input_tokens":8397},"total_cost_usd":0.4223,"modelUsage":{"claude-sonnet-5-5":{"inputTokens":56,"outputTokens":9559,"cacheReadInputTokens":1292007,"cacheCreationInputTokens":49346,"costUSD":0.4223}}}"#,
        "\n",
        r#"{"type":"result","usage":{"input_tokens":4,"output_tokens":128,"cache_read_input_tokens":65904,"cache_creation_input_tokens":595},"total_cost_usd":0.4859,"modelUsage":{"claude-sonnet-5-5":{"inputTokens":60,"outputTokens":9687,"cacheReadInputTokens":1357911,"cacheCreationInputTokens":49941,"costUSD":0.4859}}}"#,
    ));
    assert_eq!(got.output, 9687);
    assert_eq!(got.input, 60);
    assert_eq!(got.cache_read, Some(1_357_911));
    assert_eq!(got.cache_write, Some(49_941));
    assert_eq!(got.reported_cost_usd, Some(0.4859));
}

/// Without `modelUsage`, the segments are added up; the cost is still the
/// last record's running total, never a sum of running totals.
#[test]
fn claude_segments_are_added_when_the_session_totals_are_missing() {
    let got = metrics(concat!(
        r#"{"type":"result","usage":{"input_tokens":10,"output_tokens":100,"cache_read_input_tokens":1000,"cache_creation_input_tokens":50},"total_cost_usd":0.10}"#,
        "\n",
        r#"{"type":"result","usage":{"input_tokens":2,"output_tokens":20,"cache_read_input_tokens":300,"cache_creation_input_tokens":5},"total_cost_usd":0.13}"#,
    ));
    assert_eq!((got.input, got.output), (12, 120));
    assert_eq!(got.cache_read, Some(1300));
    assert_eq!(got.cache_write, Some(55));
    assert_eq!(got.reported_cost_usd, Some(0.13));
}

/// A session that called a second model counts both.
#[test]
fn claude_session_totals_cover_every_model() {
    let got = metrics(
        r#"{"type":"result","usage":{"input_tokens":5,"output_tokens":50},"total_cost_usd":0.2,"modelUsage":{"claude-sonnet-5-5":{"inputTokens":5,"outputTokens":50,"cacheReadInputTokens":100,"cacheCreationInputTokens":10},"claude-haiku-5-5":{"inputTokens":7,"outputTokens":30,"cacheReadInputTokens":0,"cacheCreationInputTokens":0}}}"#,
    );
    assert_eq!((got.input, got.output), (12, 80));
    assert_eq!(got.cache_read, Some(100));
}

/// Pi prices every message from a flat table. A message written while the
/// provider charges double costs double; one outside those hours does not.
#[test]
fn a_pi_message_is_priced_for_when_it_was_written() {
    let stream = concat!(
        r#"{"type":"message_end","message":{"role":"assistant","model":"deepseek-v4.1-flash","timestamp":1000,"content":[],"usage":{"input":10,"output":4,"cost":{"total":0.04}}}}"#,
        "\n",
        r#"{"type":"message_end","message":{"role":"assistant","model":"deepseek-v4.1-flash","timestamp":2000,"content":[],"usage":{"input":7,"output":2,"cost":{"total":0.02}}}}"#,
        "\n",
        r#"{"type":"message_end","message":{"role":"assistant","model":"qwen3.8-flash","timestamp":1000,"content":[],"usage":{"input":7,"output":2,"cost":{"total":0.01}}}}"#,
    );
    let flat = metrics(stream);
    assert!((flat.reported_cost_usd.unwrap() - 0.07).abs() < 1e-9);

    let peak = super::metrics_priced(stream, &|model, at| {
        if model == "deepseek-v4.1-flash" && at < 1500 {
            2.0
        } else {
            1.0
        }
    });
    assert!((peak.reported_cost_usd.unwrap() - 0.11).abs() < 1e-9);
    // Tokens are what they were; only the price moved.
    assert_eq!((peak.input, peak.output), (flat.input, flat.output));
}

#[test]
fn claude_repeated_snapshot_counts_new_tools_once() {
    let got = metrics(concat!(
            "{\"type\":\"assistant\",\"message\":{\"id\":\"a\",\"content\":[{\"type\":\"tool_use\",\"id\":\"tool1\"}]}}\n",
            "{\"type\":\"assistant\",\"message\":{\"id\":\"a\",\"content\":[{\"type\":\"tool_use\",\"id\":\"tool1\"},{\"type\":\"tool_use\",\"id\":\"tool2\"}]}}"
        ));
    assert_eq!(got.turns, Some(1));
    assert_eq!(got.tool_calls, Some(2));
}

#[test]
fn measured_assistant_with_no_tools_reports_zero_calls() {
    let got = metrics(
        r#"{"type":"message_end","message":{"role":"assistant","content":[],"usage":{"input":1,"output":2}}}"#,
    );
    assert_eq!(got.tool_calls, Some(0));
}

#[test]
fn pi_counts_final_usage_cache_cost_and_effort_once() {
    let stream = [
            r#"{"type":"message_update","usage":{"input":5,"output":2}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","model":"test","content":[{"type":"toolCall","id":"a"}],"usage":{"input":10,"output":4,"cacheRead":12,"cacheWrite":3,"cost":{"total":0.04}}}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","content":[],"usage":{"input":7,"output":2,"cost":{"total":0.02}}}}"#,
        ].join("\n");
    let got = metrics(&stream);
    assert_eq!(
        (got.input, got.output, got.cache_read, got.cache_write),
        (17, 6, Some(12), Some(3))
    );
    assert_eq!((got.turns, got.tool_calls), (Some(2), Some(1)));
    assert!((got.reported_cost_usd.unwrap() - 0.06).abs() < 0.000001);
    assert_eq!(got.actual_model.as_deref(), Some("test"));
}

#[test]
fn interrupted_claude_stream_keeps_latest_usage_per_message() {
    let stream = [
            r#"{"type":"assistant","message":{"id":"one","usage":{"input_tokens":5,"output_tokens":12}}}"#,
            r#"{"type":"assistant","message":{"id":"one","usage":{"input_tokens":5,"output_tokens":23}}}"#,
            r#"{"type":"assistant","message":{"id":"two","usage":{"input_tokens":9,"output_tokens":4}}}"#,
        ].join("\n");
    let got = metrics(&stream);
    assert_eq!((got.input, got.output), (14, 27));
    assert_eq!(got.turns, Some(2));
}

#[test]
fn claude_result_overrides_repeated_message_snapshots() {
    let stream = [
            r#"{"type":"assistant","message":{"id":"same","content":[{"type":"tool_use","id":"call"}],"usage":{"input_tokens":2,"output_tokens":10}}}"#,
            r#"{"type":"assistant","message":{"id":"same","content":[{"type":"tool_use","id":"call"}],"usage":{"input_tokens":2,"output_tokens":15}}}"#,
            r#"{"type":"result","usage":{"input_tokens":3,"output_tokens":50,"cache_read_input_tokens":9,"cache_creation_input_tokens":7},"total_cost_usd":0.12}"#,
        ].join("\n");
    let got = metrics(&stream);
    assert_eq!(
        (got.input, got.output, got.cache_read, got.cache_write),
        (3, 50, Some(9), Some(7))
    );
    assert_eq!((got.turns, got.tool_calls), (Some(1), Some(1)));
    assert_eq!(got.reported_cost_usd, Some(0.12));
}

#[test]
fn missing_usage_is_unknown() {
    let got = metrics("{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\"}}");
    assert!(!got.measured);
    assert_eq!(got.reported_cost_usd, None);
}

#[test]
fn a_repeated_snapshot_is_one_message_not_a_sum() {
    let stream = [
            r#"{"type":"message_start","message":{"role":"assistant"}}"#,
            r#"{"type":"message_update","usage":{"input":100,"output":10}}"#,
            r#"{"type":"message_update","usage":{"input":180,"output":30}}"#,
            r#"{"type":"message_update","usage":{"input":180,"output":30}}"#,
            r#"{"type":"message_update","usage":{"input":180,"output":30}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","usage":{"input":180,"output":30}}}"#,
        ]
        .join("\n");
    assert_eq!(totals(&stream), (180, 30));
}

#[test]
fn finished_messages_add_up() {
    let stream = [
        r#"{"type":"message_update","usage":{"input":100,"output":10}}"#,
        r#"{"type":"message_end","message":{"usage":{"input":120,"output":25}}}"#,
        r#"{"type":"message_update","usage":{"input":300,"output":40}}"#,
        r#"{"type":"message_end","message":{"usage":{"input":350,"output":60}}}"#,
    ]
    .join("\n");
    assert_eq!(totals(&stream), (470, 85));
}

#[test]
fn a_stream_without_usage_spent_nothing_recorded() {
    let stream = r#"{"type":"message_end","message":{"role":"assistant"}}"#;
    assert_eq!(totals(stream), (0, 0));
    assert_eq!(totals(""), (0, 0));
}

#[test]
fn a_null_usage_at_the_end_keeps_the_last_snapshot() {
    let stream = [
        r#"{"type":"message_start","message":{"role":"assistant"}}"#,
        r#"{"type":"message_update","usage":{"input":70,"output":14}}"#,
        r#"{"type":"message_end","message":{"role":"assistant","usage":null}}"#,
    ]
    .join("\n");
    assert_eq!(totals(&stream), (70, 14));
}

#[test]
fn claude_records_add_up_with_their_own_counter_names() {
    let stream = [
            r#"{"type":"system","subtype":"init","session_id":"fixture"}"#,
            r#"{"type":"assistant","message":{"role":"assistant","usage":{"input_tokens":120,"output_tokens":25,"cache_read_input_tokens":0}}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","usage":{"input_tokens":350,"output_tokens":60,"cache_read_input_tokens":0}}}"#,
            r#"{"type":"result","subtype":"success","usage":{"input_tokens":470,"output_tokens":85}}"#,
        ]
        .join("\n");
    assert_eq!(totals(&stream), (470, 85));
}

#[test]
fn a_message_the_stream_never_finished_keeps_its_last_snapshot() {
    let stream = [
        r#"{"type":"message_update","usage":{"input":40,"output":8}}"#,
        r#"{"type":"message_update","usage":{"input":60,"output":12}}"#,
    ]
    .join("\n");
    assert_eq!(totals(&stream), (60, 12));
}
