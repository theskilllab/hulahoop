//! Reading Lumi's answer out of whatever text a model wrote.
//!
//! Lumi is asked for one JSON object, `{"reply": ..., "chips": ...,
//! "skipped": ...}`.
//! Models wrap it in fences, put prose around it, encode it twice, write
//! several, stop half-way or put real line breaks inside its strings. The
//! reader finds the last whole answer object in all of those; when there is
//! none, the text itself is the reply, and never the raw object.

use serde_json::{Map, Value};
use std::str::Chars;

mod lists;

pub use lists::{lumi_chips, lumi_skipped, LumiSkipped};

/// How many `{` positions the reader tries before it gives up, so a long
/// answer full of braces stays cheap to read.
const MAX_CANDIDATES: usize = 200;

/// How many times a reply that itself holds an answer object is unwrapped.
const MAX_UNWRAPS: usize = 2;

/// Whether Lumi's answer was the object it was asked for, or only text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LumiFormat {
    /// An answer object was found: reply and lists are as Lumi gave them.
    Object,
    /// No answer object: the reply is the text as written, with no lists.
    Text,
}

impl LumiFormat {
    /// The name the runner reports in a Lumi job result.
    pub fn as_str(self) -> &'static str {
        match self {
            LumiFormat::Object => "object",
            LumiFormat::Text => "text",
        }
    }
}

/// Lumi's answer, read out of a model's final text.
#[derive(Debug, Clone, PartialEq)]
pub struct LumiAnswer {
    /// What Lumi says to the person, as markdown.
    pub reply: String,
    /// Quick replies the person can pick, at most four.
    pub chips: Vec<String>,
    /// What Lumi chose not to do, at most twenty.
    pub skipped: Vec<LumiSkipped>,
    /// Whether an answer object was found.
    pub format: LumiFormat,
}

/// Lumi's reply and lists out of the final text a harness printed.
pub fn read_lumi_answer(text: &str) -> LumiAnswer {
    let text = unquote(text);
    let found = Candidates::find(&text);
    found
        .answer(MAX_UNWRAPS)
        .unwrap_or_else(|| fallback(&text, &found.truncated))
}

/// The text inside a whole-text JSON string literal, or the text as it is.
fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.starts_with('"') {
        if let Ok(Value::String(inner)) = serde_json::from_str(trimmed) {
            return inner;
        }
    }
    text.to_string()
}

/// The JSON objects found in a text, and where each object that never closed
/// begins.
#[derive(Default)]
struct Candidates {
    objects: Vec<Map<String, Value>>,
    truncated: Vec<usize>,
}

impl Candidates {
    fn find(text: &str) -> Candidates {
        let mut found = Candidates::default();
        let mut from = 0;
        for _ in 0..MAX_CANDIDATES {
            let Some(offset) = text[from..].find('{') else {
                break;
            };
            let start = from + offset;
            from = start + 1;
            match scan(&text[start..]) {
                Scan::Balanced { len, json } => {
                    if let Ok(Value::Object(object)) = serde_json::from_str(&json) {
                        found.objects.push(object);
                        from = start + len;
                    }
                }
                Scan::Truncated => found.truncated.push(start),
            }
        }
        found
    }

    /// The last answer object, unwrapped when its reply holds another one.
    fn answer(&self, unwraps: usize) -> Option<LumiAnswer> {
        let object = self.objects.iter().rev().find(|object| is_answer(object))?;
        let reply = object
            .get("reply")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let value = Value::Object(object.clone());
        let chips = lumi_chips(&value);
        let skipped = lumi_skipped(&value);
        if unwraps > 0 {
            if let Some(inner) = inner_answer(&reply, unwraps - 1) {
                return Some(LumiAnswer {
                    chips: non_empty_or(inner.chips, chips),
                    skipped: non_empty_or(inner.skipped, skipped),
                    ..inner
                });
            }
        }
        Some(LumiAnswer {
            reply,
            chips,
            skipped,
            format: LumiFormat::Object,
        })
    }
}

/// The inner answer's list when it holds anything, else the outer one.
fn non_empty_or<T>(inner: Vec<T>, outer: Vec<T>) -> Vec<T> {
    if inner.is_empty() {
        outer
    } else {
        inner
    }
}

/// An old answer that is only a `proposal` still counts, so its reply is not
/// shown as raw JSON.
fn is_answer(object: &Map<String, Value>) -> bool {
    object.get("reply").is_some_and(Value::is_string)
        || object.get("proposal").is_some_and(Value::is_object)
}

/// The answer a double-encoded reply holds. Only a reply that starts with an
/// object or a fence is looked into, so a reply that mentions JSON stays.
fn inner_answer(reply: &str, unwraps: usize) -> Option<LumiAnswer> {
    let trimmed = reply.trim();
    if !trimmed.starts_with('{') && !trimmed.starts_with("```") {
        return None;
    }
    Candidates::find(trimmed).answer(unwraps)
}

enum Scan {
    /// The object closed after `len` bytes; `json` is it with raw control
    /// characters in its strings escaped.
    Balanced {
        len: usize,
        json: String,
    },
    Truncated,
}

/// The object that starts the text, read up to the brace that closes it.
fn scan(text: &str) -> Scan {
    let mut json = String::new();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ if ch < ' ' => {
                    push_control_escape(&mut json, ch);
                    continue;
                }
                _ => {}
            }
        } else {
            match ch {
                '"' => in_string = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        json.push(ch);
        if depth == 0 {
            return Scan::Balanced {
                len: index + ch.len_utf8(),
                json,
            };
        }
    }
    Scan::Truncated
}

fn push_control_escape(json: &mut String, ch: char) {
    match ch {
        '\n' => json.push_str("\\n"),
        '\r' => json.push_str("\\r"),
        '\t' => json.push_str("\\t"),
        _ => json.push_str(&format!("\\u{:04x}", ch as u32)),
    }
}

/// The reply when no answer object could be read: the reply of an object cut
/// off mid-way, or else the text itself, with JSON shown as code.
fn fallback(text: &str, truncated: &[usize]) -> LumiAnswer {
    let reply = truncated
        .iter()
        .rev()
        .find_map(|start| truncated_reply(&text[*start..]))
        .unwrap_or_else(|| shown_as_text(text));
    LumiAnswer {
        reply,
        chips: Vec::new(),
        skipped: Vec::new(),
        format: LumiFormat::Text,
    }
}

/// The `reply` string of an object that never closed, as far as it goes.
fn truncated_reply(object: &str) -> Option<String> {
    let value = object
        .strip_prefix('{')?
        .trim_start()
        .strip_prefix("\"reply\"")?
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    Some(decode_string(value))
}

/// A JSON string's content up to its closing quote or the end of the text.
/// A bad escape is kept as written; one cut off at the end is dropped.
fn decode_string(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('b') => out.push('\u{8}'),
                Some('f') => out.push('\u{c}'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Some(decoded) = decode_unicode(&hex, &mut chars) {
                        out.push(decoded);
                    }
                }
                Some(other) => out.push(other),
                None => break,
            },
            _ => out.push(ch),
        }
    }
    out
}

/// One `\uXXXX` escape, reading the low half of a surrogate pair when the
/// first half needs it. `None` for an escape that was cut off or is broken.
fn decode_unicode(hex: &str, rest: &mut Chars) -> Option<char> {
    let high = u32::from_str_radix(hex, 16)
        .ok()
        .filter(|_| hex.len() == 4)?;
    if !(0xD800..0xDC00).contains(&high) {
        return char::from_u32(high);
    }
    let pair: String = rest.by_ref().take(6).collect();
    let low = u32::from_str_radix(pair.strip_prefix("\\u")?, 16)
        .ok()
        .filter(|low| (0xDC00..0xE000).contains(low))?;
    char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00))
}

/// The text with one enclosing fence removed; JSON that is not an answer is
/// fenced as code so it never reads as one.
fn shown_as_text(text: &str) -> String {
    let body = without_fence(text.trim());
    match serde_json::from_str::<Value>(body) {
        Ok(value) if value.is_object() || value.is_array() => format!("```json\n{body}\n```"),
        _ => body.to_string(),
    }
}

fn without_fence(text: &str) -> &str {
    let Some(inner) = text
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
    else {
        return text;
    };
    match inner.split_once('\n') {
        Some((_language, body)) => body.trim(),
        None => text,
    }
}
