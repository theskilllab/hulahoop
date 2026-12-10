//! What is kept of a Lumi job's result: the reply, chips and skipped entries
//! the runner read, with a note when the answer was not the object Lumi was
//! asked for.

use anyhow::Result;
use hulahoop_core::{lumi_chips, lumi_skipped};
use serde::Serialize;
use serde_json::Value;

/// Added below a reply the runner could only read as text. Such a reply is
/// shown as written, with no chips or skipped entries.
pub const LUMI_FORMAT_NOTE: &str =
    "_Lumi's answer was not in the expected format, so it is shown as written._";

/// What is stored of an answer: its body, and its lists as JSON text.
pub(super) struct Answer {
    pub body: String,
    pub chips: Option<String>,
    pub skipped: Option<String>,
}

/// What to store for a finished job's `result`. A result without `format`
/// came from an older runner and is read as an object; a `proposal` in it is
/// ignored.
pub(super) fn answer_body(result: &Value) -> Result<Answer> {
    let reply = result["reply"].as_str().unwrap_or_default().to_string();
    if result["format"].as_str() == Some("text") {
        return Ok(Answer {
            body: format!("{reply}\n\n{LUMI_FORMAT_NOTE}"),
            chips: None,
            skipped: None,
        });
    }
    let chips = json_text(&lumi_chips(result))?;
    let skipped = json_text(&lumi_skipped(result))?;
    let body = if reply.is_empty() && chips.is_none() && skipped.is_none() {
        "Lumi answered with nothing.".to_string()
    } else {
        reply
    };
    Ok(Answer {
        body,
        chips,
        skipped,
    })
}

/// A list as JSON text, or `None` when it is empty.
fn json_text<T: Serialize>(list: &[T]) -> Result<Option<String>> {
    if list.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(list)?))
}
