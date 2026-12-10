//! The person tool for a turn a decision model's reading stopped: pass it on
//! as finished. The rule and its refusal are the engine's (`turn_reading.rs`).

use super::person_tools::task;
use super::tools::{Args, Kind, Tool, When, TASK};
use super::Touched;
use crate::engine::Engine;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "pass_turn",
    kind: Kind::Person,
    when: When::Always,
    about: "Pass a turn the decision model stopped: the agent recorded it as done, the model read its closing message as asking something, saying the work could not be done or needing something only a person can give, and the task was blocked. Passing says the turn was finished, and the task goes on to the next agent as it would have. Refused on a task that is not waiting on such a reading; to answer the agent instead, use `answer_question`.",
    params: &[TASK],
}];

/// Whether `tool` is one of the person tools here.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS
        .iter()
        .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    match tool {
        "pass_turn" => {
            let passed = engine.pass_turn_as(issue.id, Some(user)).await?;
            Ok(json!({ "key": passed.issue_key, "status": passed.status }))
        }
        other => bail!("no turn tool {other}"),
    }
}
