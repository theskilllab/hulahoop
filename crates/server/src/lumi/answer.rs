//! What is kept of a Lumi job's result: the reply and proposal the runner
//! read, with a note when the answer was not the object Lumi was asked for.

use serde_json::Value;

/// Added below a reply the runner could only read as text. Such a reply is
/// shown as written, and any proposal in it is dropped.
pub const LUMI_FORMAT_NOTE: &str =
    "_Lumi's answer was not in the expected format, so it is shown as written, without a proposal._";

/// The body and proposal to store for a finished job's `result`. A result
/// without `format` came from an older runner and is read as an object.
pub(super) fn answer_body(result: &Value) -> (String, Option<Value>) {
    let reply = result["reply"].as_str().unwrap_or_default().to_string();
    if result["format"].as_str() == Some("text") {
        return (format!("{reply}\n\n{LUMI_FORMAT_NOTE}"), None);
    }
    let proposal = result.get("proposal").filter(|p| p.is_object()).cloned();
    if reply.is_empty() && proposal.is_none() {
        return ("Lumi answered with nothing.".to_string(), None);
    }
    (reply, proposal)
}
