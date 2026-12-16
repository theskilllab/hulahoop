//! The run tool that ends a turn by returning the task to an earlier agent of
//! its status. The rules and their refusals are the engine's
//! (`engine/returns.rs`); this records the return, which takes effect when
//! the turn ends.

use super::run_tools::QUESTION_MAX_BYTES;
use super::tools::Args;
use super::tools::{required, Kind, Tool, Type, When};
use crate::engine::Engine;
use crate::model::{Issue, Run};
use anyhow::{bail, Result};
use serde_json::{json, Value};

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "return_task",
    kind: Kind::Run,
    when: When::Always,
    about: "End this turn by returning the task to an agent that comes before you in the same status, because its output (the plan, the tests) must change before your turn can go on. It runs with your reason, and your turn comes again after it. Not for a decision only a person can make: use ask_question. Takes effect when the turn ends and replaces an earlier verdict or question.",
    params: &[
        required("to", Type::Text, "The name of an agent that comes before you in this status."),
        required("reason", Type::Text, "Why its work must change before yours can go on, at most 4096 bytes; it reads this."),
    ],
}];

/// Record the return. The reason is checked first, as `ask_question` checks
/// its question, since a second return turns it into one.
pub(super) async fn record(
    engine: &Engine,
    run: &Run,
    issue: &Issue,
    args: &Args,
) -> Result<Value> {
    let reason = args.given("reason").trim();
    if reason.is_empty() {
        bail!("a return needs a reason");
    }
    if reason.len() > QUESTION_MAX_BYTES {
        bail!("a reason is at most {QUESTION_MAX_BYTES} bytes");
    }
    let recorded = engine
        .record_return(run, issue, args.given("to"), reason)
        .await?;
    let mut result = json!({
        "recorded": "return",
        "to": recorded.to,
        "takes_effect": "when the turn ends",
    });
    if recorded.again {
        result["warning"] = json!(format!(
            "You have already returned this task to {} in {}. A second return is not carried out: the task goes to a person, with your reason as the question.",
            recorded.to,
            recorded.status.title()
        ));
    }
    Ok(result)
}
