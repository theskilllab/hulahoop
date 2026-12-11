//! The person tools for a question Lumi leaves on a task: Lumi asks with
//! `ask_person`, a person answers with `answer_lumi`. The rules and their
//! refusals are the engine's (`engine/lumi_questions.rs`).

use super::person_tools::{task, Actor};
use super::tools::Args;
use super::tools::{required, Kind, Tool, Type, When, TASK};
use super::Touched;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::CommentService;
use anyhow::{bail, Result};
use serde_json::{json, Value};

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "ask_person",
        kind: Kind::Person,
        when: When::Always,
        about: "Leave a question about a task for a person; it waits in the Inbox until answered. One open question per task. Lumi only.",
        params: &[TASK, required("question", Type::Text, "What you need to know, at most 4096 bytes.")],
    },
    Tool {
        name: "answer_lumi",
        kind: Kind::Person,
        when: When::Always,
        about: "Answer the question Lumi left on a task; the answer is your comment on it.",
        params: &[TASK, required("answer", Type::Text, "The answer, stored as your comment.")],
    },
];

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
    match tool {
        "ask_person" => ask_person(engine, actor, args, touched).await,
        "answer_lumi" => answer_lumi(engine, actor, args, touched).await,
        other => bail!("no ask tool {other}"),
    }
}

async fn ask_person(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    if actor.lumi.is_none() {
        bail!("only Lumi asks through the Inbox; use comment to write on a task");
    }
    let issue = task(engine, actor.user, args, touched).await?;
    let id = engine
        .ask_for_lumi(issue.id, args.given("question"))
        .await?;
    let created_at = CommentService::new(&engine.db).created_at(id).await?;
    Ok(json!({ "id": id, "key": issue.issue_key, "created_at": created_at }))
}

async fn answer_lumi(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    if actor.lumi.is_some() {
        bail!("Lumi does not answer its own question");
    }
    let issue = task(engine, actor.user, args, touched).await?;
    let comment = engine
        .answer_lumi_question(issue.id, args.given("answer"), Some(actor.user))
        .await?;
    Ok(json!({ "key": issue.issue_key, "comment": comment }))
}

/// `read_task`'s `lumi_question`: Lumi's open question on the task, or null.
pub(super) async fn open_question_json(engine: &Engine, issue: &Issue) -> Result<Value> {
    let Some(id) = issue.open_lumi_question() else {
        return Ok(Value::Null);
    };
    let Some(question) = CommentService::new(&engine.db).find(id).await? else {
        return Ok(Value::Null);
    };
    Ok(json!({ "id": question.id, "question": question.body,
               "asked_at": question.created_at.to_rfc3339() }))
}
