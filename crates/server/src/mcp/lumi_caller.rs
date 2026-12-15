//! Lumi as a caller: the token a Lumi question's job is handed, and what it
//! stands for. The token is the asking person, marked as Lumi, and lives only
//! while the question's job runs.

use super::token_key;
use super::tools::Tool;
use crate::engine::Engine;
use crate::services::RunnerJobService;
use anyhow::Result;
use ring::hmac;
use serde_json::{Map, Value};
use uuid::Uuid;

const LUMI_TOKEN_PREFIX: &str = "hlt_";
/// What the signed bytes start with, so a run token's signature is never a
/// Lumi token's.
const SIGNED_PREFIX: &[u8] = b"lumi:";

/// The question Lumi is answering when it calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LumiAsk {
    /// The `lumi` runner job answering the question.
    pub job: Uuid,
    /// The workspace the question was asked in.
    pub workspace: Uuid,
    pub origin: Origin,
}

/// What started the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A person asked in the panel or by a mention.
    Conversation,
    /// A routine fired, with no person in the conversation.
    Routine,
    /// The notes writer of a release: it only reads, and only its tasks.
    ReleaseNotes,
}

/// Whether `bearer` looks like a Lumi token.
pub(super) fn is_lumi_token(bearer: &str) -> bool {
    bearer.starts_with(LUMI_TOKEN_PREFIX)
}

fn signed_bytes(job: Uuid) -> Vec<u8> {
    [SIGNED_PREFIX, job.as_bytes().as_slice()].concat()
}

/// The token for the Lumi job `job`. Derived, not stored, so a re-read spec
/// hands the runner the same token.
pub async fn lumi_token(engine: &Engine, job: Uuid) -> Result<String> {
    let tag = hmac::sign(&token_key(engine).await?, &signed_bytes(job));
    Ok(format!(
        "{LUMI_TOKEN_PREFIX}{}_{}",
        job.simple(),
        hex::encode(tag.as_ref())
    ))
}

/// The asker and the question a Lumi token stands for, while its job runs.
/// `None` for a bad shape or signature, a job that is not a running `lumi`
/// job, or a payload that does not name its asker and workspace.
pub(super) async fn ask_of_token(engine: &Engine, bearer: &str) -> Result<Option<(Uuid, LumiAsk)>> {
    let Some(job) = signed_job(engine, bearer).await? else {
        return Ok(None);
    };
    let Some(row) = RunnerJobService::new(&engine.db).find(job).await? else {
        return Ok(None);
    };
    if row.kind != "lumi" || row.status != "running" {
        return Ok(None);
    }
    let payload: Value = serde_json::from_str(&row.payload).unwrap_or(Value::Null);
    let parsed = |name: &str| payload[name].as_str().and_then(|s| Uuid::try_parse(s).ok());
    let (Some(asker), Some(workspace)) = (parsed("asked_by"), parsed("workspace_id")) else {
        return Ok(None);
    };
    // Only a routine's firing puts `routine` in its job's payload, and only
    // a notes writer's job `release_notes`.
    let origin = if payload["release_notes"].is_object() {
        Origin::ReleaseNotes
    } else if payload["routine"].is_object() {
        Origin::Routine
    } else {
        Origin::Conversation
    };
    let ask = LumiAsk {
        job,
        workspace,
        origin,
    };
    Ok(Some((asker, ask)))
}

/// The job a well-signed Lumi token names, whatever its status.
async fn signed_job(engine: &Engine, bearer: &str) -> Result<Option<Uuid>> {
    let Some((id, signature)) = bearer
        .strip_prefix(LUMI_TOKEN_PREFIX)
        .and_then(|rest| rest.split_once('_'))
    else {
        return Ok(None);
    };
    let (Ok(job), Ok(signature)) = (Uuid::try_parse(id), hex::decode(signature)) else {
        return Ok(None);
    };
    let key = token_key(engine).await?;
    Ok(hmac::verify(&key, &signed_bytes(job), &signature)
        .is_ok()
        .then_some(job))
}

/// The call's arguments with the question's workspace filled in, when `tool`
/// takes a `workspace` and the call left it out. Without it a tool reads the
/// server's primary workspace, which may not be where the person asked.
pub(super) fn with_workspace(
    tool: &Tool,
    ask: &LumiAsk,
    arguments: Option<&Value>,
) -> Option<Value> {
    let takes_workspace = tool.params.iter().any(|param| param.name == "workspace");
    let given = arguments.is_some_and(|args| !args["workspace"].is_null());
    if !takes_workspace || given {
        return arguments.cloned();
    }
    let mut filled = match arguments {
        Some(Value::Object(map)) => map.clone(),
        None | Some(Value::Null) => Map::new(),
        Some(other) => return Some(other.clone()),
    };
    filled.insert("workspace".into(), Value::String(ask.workspace.to_string()));
    Some(Value::Object(filled))
}
