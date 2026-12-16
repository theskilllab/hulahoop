//! The person tool behind the app's "Comment and resume": a comment on a
//! Blocked task, then the task resumed as Resume would. The rule and its
//! refusals are the engine's (`engine/comment_resume.rs`).

use super::person_tools::{task, Actor};
use super::tools::{required, Args, Kind, Tool, Type, When, TASK};
use super::Touched;
use crate::engine::Engine;
use crate::mentions::Commenter;
use crate::services::{IssueService, RunService};
use anyhow::{bail, Result};
use serde_json::{json, Value};

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "comment_and_resume",
    kind: Kind::Person,
    when: When::Always,
    about: "Comment on a Blocked task and resume it, as the app's \"Comment and resume\" does: the comment is stored, then the task resumes as Resume would, starting the agent Resume starts, which reads the comment. Refused, writing nothing, unless the task could be resumed with the plain Resume: on an agent's question use answer_question, on a stopped turn pass_turn. When the resume cannot start, the comment is kept and the result says why. Cannot be undone.",
    params: &[TASK, required("body", Type::Text, "The comment.")],
}];

/// Whether `tool` is one of the person tools here.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS
        .iter()
        .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

pub(super) async fn call(
    engine: &Engine,
    actor: &Actor,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    if tool != "comment_and_resume" {
        bail!("no comment tool {tool}");
    }
    let issue = task(engine, actor.user, args, touched).await?;
    // Lumi writes the comment as its own; the resume is the person's it acts for.
    let by = match actor.lumi {
        Some(_) => Commenter::Lumi {
            acts_for: actor.user,
        },
        None => Commenter::Person(Some(actor.user)),
    };
    let sent = engine
        .comment_and_resume(issue.id, by, args.given("body"))
        .await?;
    let now = IssueService::new(&engine.db).get(issue.id).await?;
    let run = RunService::new(&engine.db).live_on(issue.id).await?;
    let mut result = json!({
        "key": now.issue_key,
        "comment": sent.comment,
        "resumed": sent.resumed,
        "status": now.status,
        "run": run.map(|run| run.id),
    });
    if let Some(note) = sent.note {
        result["note"] = json!(note);
    }
    Ok(result)
}
