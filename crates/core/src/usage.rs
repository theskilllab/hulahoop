//! What a run spent, read from the adapter's JSONL stream.
//!
//! pi puts `usage` on every `message_update`, and the value is cumulative
//! within one assistant message: the same snapshot repeats on later updates, so
//! the last update of a message is that message's cost. Summing every update
//! would roughly double the bill, which is why a message is added once, when it
//! finishes.
//!
//! claude can write repeated `assistant` snapshots for one message ID. Keep the
//! latest per ID during interrupted streams; a `result` record supplies
//! authoritative totals. Its usage has provider snake_case counter names.
//!
//! One claude session can write several `result` records (a turn woken again
//! after it reported). Each record's `usage` covers only its own segment, while
//! its `total_cost_usd` and `modelUsage` run on from the start of the session.
//! Keeping the last record's `usage` beside the last record's cost stored the
//! right dollars next to the tokens of the final segment alone, so the totals
//! come from `modelUsage`, or from adding the segments up when it is absent.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// A provider's final usage for one response.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Usage {
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
    cost_usd: Option<f64>,
}

/// Nullable metrics distinguish an unmetered stream from a measured zero.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Metrics {
    pub input: i64,
    pub output: i64,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub turns: Option<i64>,
    pub tool_calls: Option<i64>,
    pub reported_cost_usd: Option<f64>,
    pub actual_model: Option<String>,
    pub measured: bool,
}

impl Metrics {
    /// Everything the model read: fresh input plus cached input read and written.
    /// Providers report the cached part separately, so `input` alone undercounts.
    pub fn input_total(&self) -> i64 {
        self.input
            .saturating_add(self.cache_read.unwrap_or(0))
            .saturating_add(self.cache_write.unwrap_or(0))
    }
}

/// Sum Pi's final assistant snapshots; Claude's result record overrides its
/// repeated assistant events when present. Interrupted streams retain partial
/// distinct-message usage, with no invented provider-reported cost.
pub fn metrics(stream: &str) -> Metrics {
    metrics_priced(stream, &|_, _| 1.0)
}

/// [`metrics`], with each of Pi's per-message costs multiplied by what
/// `factor(model, unix_millis)` answers for the message. Pi prices a message
/// from a flat table; a provider that charges more at some hours is corrected
/// here, from when the message was written. Claude's cost is the provider's
/// own total and is left alone.
pub fn metrics_priced(stream: &str, factor: &dyn Fn(&str, i64) -> f64) -> Metrics {
    let mut result = Metrics::default();
    let mut open: Option<Usage> = None;
    let mut seen_messages = HashSet::new();
    let mut claude_snapshots: HashMap<String, Usage> = HashMap::new();
    let mut seen_tools = HashSet::new();
    // Every `result` segment added up, and the session totals the last one carries.
    let mut claude_segments: Option<Usage> = None;
    let mut claude_session: Option<Usage> = None;
    let mut claude_cost: Option<f64> = None;

    for line in stream.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => open = None,
            Some("message_update") => {
                if let Some(usage) = usage_of(&event) {
                    open = Some(usage);
                }
            }
            Some("message_end") => {
                let message = event.get("message");
                if let Some(message) = message {
                    if message.get("role").and_then(Value::as_str) == Some("assistant") {
                        result.turns = Some(result.turns.unwrap_or(0) + 1);
                        count_tools(&mut result, &mut seen_tools, message);
                        model_of(&mut result, message);
                    }
                }
                if let Some(mut usage) = message.and_then(usage_of).or(open) {
                    if let (Some(cost), Some(message)) = (usage.cost_usd, message) {
                        let model = message.get("model").and_then(Value::as_str);
                        let at = message.get("timestamp").and_then(Value::as_i64);
                        if let (Some(model), Some(at)) = (model, at) {
                            let by = factor(model, at);
                            if by.is_finite() && by > 0.0 {
                                usage.cost_usd = Some(cost * by);
                            }
                        }
                    }
                    add_usage(&mut result, usage);
                }
                open = None;
            }
            Some("assistant") => {
                if let Some(message) = event.get("message") {
                    let id = message.get("id").and_then(Value::as_str);
                    count_tools(&mut result, &mut seen_tools, message);
                    model_of(&mut result, message);
                    if id.is_none() || seen_messages.insert(id.unwrap().to_owned()) {
                        result.turns = Some(result.turns.unwrap_or(0) + 1);
                    }
                    if let Some(usage) = usage_of(message) {
                        if let Some(id) = id {
                            claude_snapshots.insert(id.to_owned(), usage);
                        } else {
                            add_usage(&mut result, usage);
                        }
                    }
                }
            }
            Some("result") => {
                if let Some(segment) = usage_of(&event) {
                    claude_segments = Some(match claude_segments {
                        Some(sum) => Usage {
                            input: sum.input.saturating_add(segment.input),
                            output: sum.output.saturating_add(segment.output),
                            cache_read: sum.cache_read.saturating_add(segment.cache_read),
                            cache_write: sum.cache_write.saturating_add(segment.cache_write),
                            cost_usd: None,
                        },
                        None => segment,
                    });
                }
                if let Some(session) = session_usage(&event) {
                    claude_session = Some(session);
                }
                claude_cost = event.get("total_cost_usd").and_then(Value::as_f64);
            }
            _ => {}
        }
    }
    if let Some(usage) = open {
        add_usage(&mut result, usage);
    }
    for usage in claude_snapshots.into_values() {
        add_usage(&mut result, usage);
    }
    if let Some(usage) = claude_session.or(claude_segments) {
        result.input = usage.input;
        result.output = usage.output;
        result.cache_read = Some(usage.cache_read);
        result.cache_write = Some(usage.cache_write);
        result.measured = true;
    }
    if let Some(cost) = claude_cost.filter(|cost| cost.is_finite() && *cost >= 0.0) {
        result.reported_cost_usd = Some(cost);
    }
    result
}

pub fn totals(stream: &str) -> (i64, i64) {
    let usage = metrics(stream);
    (usage.input, usage.output)
}

fn add_usage(result: &mut Metrics, usage: Usage) {
    result.measured = true;
    result.input = result.input.saturating_add(usage.input);
    result.output = result.output.saturating_add(usage.output);
    result.cache_read = Some(
        result
            .cache_read
            .unwrap_or(0)
            .saturating_add(usage.cache_read),
    );
    result.cache_write = Some(
        result
            .cache_write
            .unwrap_or(0)
            .saturating_add(usage.cache_write),
    );
    if let Some(cost) = usage
        .cost_usd
        .filter(|cost| cost.is_finite() && *cost >= 0.0)
    {
        result.reported_cost_usd = Some(result.reported_cost_usd.unwrap_or(0.0) + cost);
    }
}

/// The session's totals so far, from a `result` record's `modelUsage`: one
/// entry per model the session called, each counted from its start.
fn session_usage(event: &Value) -> Option<Usage> {
    let models = event.get("modelUsage")?.as_object()?;
    if models.is_empty() {
        return None;
    }
    let sum = |name: &str| {
        models
            .values()
            .map(|usage| usage.get(name).and_then(Value::as_i64).unwrap_or(0))
            .fold(0_i64, i64::saturating_add)
    };
    Some(Usage {
        input: sum("inputTokens"),
        output: sum("outputTokens"),
        cache_read: sum("cacheReadInputTokens"),
        cache_write: sum("cacheCreationInputTokens"),
        cost_usd: None,
    })
}

fn model_of(result: &mut Metrics, message: &Value) {
    if let Some(model) = message.get("model").and_then(Value::as_str) {
        match &result.actual_model {
            None => result.actual_model = Some(model.to_owned()),
            Some(previous) if previous != model => result.actual_model = Some("mixed".to_owned()),
            _ => {}
        }
    }
}

fn count_tools(result: &mut Metrics, seen: &mut HashSet<String>, message: &Value) {
    result.tool_calls.get_or_insert(0);
    for block in message
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let kind = block.get("type").and_then(Value::as_str);
        if kind != Some("toolCall") && kind != Some("tool_use") {
            continue;
        }
        let id = block
            .get("id")
            .or_else(|| block.get("toolCallId"))
            .and_then(Value::as_str);
        if id.is_none() || seen.insert(id.unwrap().to_owned()) {
            result.tool_calls = Some(result.tool_calls.unwrap_or(0) + 1);
        }
    }
}

fn usage_of(value: &Value) -> Option<Usage> {
    // An explicit null (or a non-object) is an adapter saying nothing, so the
    // message keeps the last snapshot it reported instead of reading as zero.
    let usage = value.get("usage").filter(|usage| usage.is_object())?;
    Some(Usage {
        input: counter(usage, "input", "input_tokens"),
        output: counter(usage, "output", "output_tokens"),
        cache_read: counter(usage, "cacheRead", "cache_read_input_tokens"),
        cache_write: usage
            .get("cacheWrite")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| {
                counter(
                    usage,
                    "cache_creation_input_tokens",
                    "cache_creation_input_tokens",
                )
            }),
        cost_usd: usage
            .get("cost")
            .and_then(|cost| cost.get("total"))
            .and_then(Value::as_f64),
    })
}

/// pi names the counters `input`/`output`; claude's provider names them
/// `input_tokens`/`output_tokens`. A missing counter is zero.
fn counter(usage: &Value, camel: &str, snake: &str) -> i64 {
    usage
        .get(camel)
        .or_else(|| usage.get(snake))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "usage/tests/input_total_tests.rs"]
mod input_total_tests;
