//! MCP over HTTP at `POST /mcp`: one JSON-RPC request in, one JSON response
//! out, no session and no stream. The bearer decides who calls and which tools
//! it sees: a run token (`hrt_`, one run, dead when the run ends), a Lumi
//! token (`hlt_`, the asking person marked as Lumi, dead when the question's
//! job ends) or any credential `Authenticator::resolve` accepts (a person).
//! Every `tools/call`
//! leaves a row in `mcp_calls`. `docs/MCP.md` is the published contract.

mod activity_tools;
mod artifact_tools;
mod ask_tools;
mod branch_tools;
mod change_tools;
mod checklist_tools;
mod comment_resume_tools;
pub(crate) mod effects;
mod folder_tools;
mod link_tools;
mod lumi_caller;
mod marker_tools;
mod note_tools;
mod person_tools;
mod project_repositories;
mod proposal_tools;
mod pull_action_tools;
mod pull_request_tools;
mod release_tools;
mod report_tools;
mod repository_tools;
mod return_tools;
pub(crate) mod room_tools;
mod routine_tools;
mod run_tools;
mod split_tools;
mod tools;
mod turn_tools;
pub(crate) mod undo;
mod updates_tools;
mod writer_caller;

#[cfg(test)]
mod tests;

use crate::api::ApiState;
use crate::auth::{self, Authenticator};
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::mcp_calls::NewMcpCall;
use crate::services::IssueService;
use crate::services::RunService;
use crate::services::{McpCallService, SettingService};
use anyhow::anyhow;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use lumi_caller::LumiAsk;
use person_tools::Actor;
use rand::RngCore;
use ring::hmac;
use serde_json::{json, Value};
use std::sync::Arc;
use tools::{Args, Kind};
use undo::UndoCall;
use uuid::Uuid;

pub use lumi_caller::lumi_token;
pub(crate) use undo::call_as_person;

const RUN_TOKEN_PREFIX: &str = "hrt_";
const RUN_TOKEN_KEY: &str = "mcp_run_token_key";
const PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2025-03-26"];
/// What a call's arguments are cut to in its record.
const RECORDED_ARGUMENTS_BYTES: usize = 4096;

/// Who is calling, as the bearer token says.
pub enum Caller {
    /// A run token: this run and its task, nothing else.
    Run { run: Box<Run>, issue: Box<Issue> },
    /// The server token, a session or a personal API token.
    Person { user: Uuid },
    /// A Lumi token: the asking person, answering one question.
    Lumi { user: Uuid, ask: LumiAsk },
}

impl Caller {
    fn kind(&self) -> Kind {
        match self {
            Self::Run { .. } => Kind::Run,
            Self::Person { .. } | Self::Lumi { .. } => Kind::Person,
        }
    }
}

/// What a tool call touched, for its record.
#[derive(Default)]
pub(crate) struct Touched {
    pub workspace: Option<Uuid>,
    pub issue: Option<Uuid>,
    /// The call that would put the change back, when the handler knows one.
    pub undo: Option<UndoCall>,
    /// The artifact the call read, when it read one.
    pub artifact: Option<Uuid>,
}

pub fn router(state: Arc<ApiState>) -> Router {
    // Only POST: axum answers GET and DELETE with 405 and `Allow: POST`.
    Router::new().route("/mcp", post(handle)).with_state(state)
}

/// The run token for `run_id`. Derived, not stored, so a re-read spec hands the
/// runner the same token.
pub async fn run_token(engine: &Engine, run_id: Uuid) -> anyhow::Result<String> {
    let tag = hmac::sign(&token_key(engine).await?, run_id.as_bytes());
    Ok(format!(
        "{RUN_TOKEN_PREFIX}{}_{}",
        run_id.simple(),
        hex::encode(tag.as_ref())
    ))
}

/// The key run tokens are signed with, made on first use and kept in `meta`.
pub(super) async fn token_key(engine: &Engine) -> anyhow::Result<hmac::Key> {
    let mut fresh = [0u8; 32];
    rand::rng().fill_bytes(&mut fresh);
    let settings = SettingService::new(&engine.db);
    settings
        .set_if_absent(RUN_TOKEN_KEY, &hex::encode(fresh))
        .await?;
    let stored = settings
        .get(RUN_TOKEN_KEY)
        .await?
        .ok_or_else(|| anyhow!("the run token key is missing"))?;
    Ok(hmac::Key::new(hmac::HMAC_SHA256, &hex::decode(stored)?))
}

/// The run a well-signed run token names, whatever its status.
async fn run_of_token(engine: &Engine, token: &str) -> anyhow::Result<Option<Uuid>> {
    let Some((id, signature)) = token
        .strip_prefix(RUN_TOKEN_PREFIX)
        .and_then(|rest| rest.split_once('_'))
    else {
        return Ok(None);
    };
    let (Ok(run_id), Ok(signature)) = (Uuid::try_parse(id), hex::decode(signature)) else {
        return Ok(None);
    };
    let key = token_key(engine).await?;
    Ok(hmac::verify(&key, run_id.as_bytes(), &signature)
        .is_ok()
        .then_some(run_id))
}

/// Who `bearer` is. A run token counts only while its run is live, a Lumi
/// token only while its job runs.
pub async fn resolve(state: &ApiState, bearer: &str) -> anyhow::Result<Option<Caller>> {
    let engine = &state.engine;
    if lumi_caller::is_lumi_token(bearer) {
        let asked = lumi_caller::ask_of_token(engine, bearer).await?;
        return Ok(asked.map(|(user, ask)| Caller::Lumi { user, ask }));
    }
    if bearer.starts_with(RUN_TOKEN_PREFIX) {
        let Some(run_id) = run_of_token(engine, bearer).await? else {
            return Ok(None);
        };
        let Ok(run) = RunService::new(&engine.db).get(run_id).await else {
            return Ok(None);
        };
        if !run.status_enum().is_live() {
            return Ok(None);
        }
        let issue = IssueService::new(&engine.db).get(run.issue_id).await?;
        return Ok(Some(Caller::Run {
            run: Box::new(run),
            issue: Box::new(issue),
        }));
    }
    let people = Authenticator::new(engine.clone(), state.token.clone());
    Ok(people
        .resolve(bearer)
        .await?
        .map(|user| Caller::Person { user: user.id }))
}

async fn handle(State(state): State<Arc<ApiState>>, headers: HeaderMap, body: Bytes) -> Response {
    let caller = match resolve(&state, auth::bearer(&headers)).await {
        Ok(Some(caller)) => caller,
        Ok(None) => {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                Json(json!({ "error": "unauthorized" })),
            )
                .into_response()
        }
        Err(error) => {
            tracing::error!("resolving an MCP caller: {error:#}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    // Agents' HTTP clients send no Origin; a browser page does, and only the
    // desktop's may call.
    if let Some(origin) = headers.get(header::ORIGIN) {
        if !crate::DESKTOP_ORIGINS
            .iter()
            .any(|allowed| origin == allowed)
        {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
        }
    }
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(rpc_error(Value::Null, -32700, "parse error")),
        )
            .into_response();
    };
    if !message.is_object() {
        let why = if message.is_array() {
            "batches are not supported"
        } else {
            "a request is a JSON object"
        };
        return (
            StatusCode::BAD_REQUEST,
            Json(rpc_error(Value::Null, -32600, why)),
        )
            .into_response();
    }
    // A notification has no id and gets no answer.
    let Some(id) = message.get("id").cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let method = message["method"].as_str().unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let reply = match dispatch(&state.engine, &caller, method, &params).await {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => rpc_error(id, code, &message),
    };
    Json(reply).into_response()
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

type RpcResult = Result<Value, (i64, String)>;

async fn dispatch(engine: &Engine, caller: &Caller, method: &str, params: &Value) -> RpcResult {
    match method {
        "initialize" => Ok(initialize(params)),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let choosing = choosing(engine, caller).await?;
            let mut listed = tools::listed(caller.kind(), choosing);
            if let Caller::Lumi { ask, .. } = caller {
                listed.retain(|tool| writer_caller::lists(ask, tool["name"].as_str()));
            }
            Ok(json!({ "tools": listed }))
        }
        "tools/call" => call_tool(engine, caller, params).await,
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or_default();
    let version = PROTOCOL_VERSIONS
        .into_iter()
        .find(|known| *known == asked)
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "hulahoop", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "The tools you see depend on your token: a run token reaches only its own run and task, a personal token what its person may do. Turn results (a verdict, a question, a commit title) take effect when the turn ends.",
    })
}

/// Whether `caller` is a run whose task's repository is open to choose, read
/// afresh: a turn that has just been given a repository no longer chooses.
async fn choosing(engine: &Engine, caller: &Caller) -> Result<bool, (i64, String)> {
    let Caller::Run { issue, .. } = caller else {
        return Ok(false);
    };
    let open = async {
        let issue = IssueService::new(&engine.db).get(issue.id).await?;
        engine.open_repository_choice(&issue).await
    };
    match open.await {
        Ok(repos) => Ok(!repos.is_empty()),
        Err(error) => Err((-32603, format!("{error:#}"))),
    }
}

async fn call_tool(engine: &Engine, caller: &Caller, params: &Value) -> RpcResult {
    let name = params["name"].as_str().unwrap_or_default();
    let choosing = choosing(engine, caller).await?;
    let tool = tools::find(caller.kind(), name, choosing).ok_or_else(|| {
        (
            -32602,
            format!("there is no tool named {name:?} for this token"),
        )
    })?;
    let arguments = match caller {
        Caller::Lumi { ask, .. } => lumi_caller::with_workspace(tool, ask, params.get("arguments")),
        _ => params.get("arguments").cloned(),
    };
    let args = tools::validate(tool, arguments.as_ref()).map_err(|why| (-32602, why))?;
    let mut touched = Touched::default();
    let outcome = run_call(engine, caller, name, &args, &mut touched).await;
    let error = outcome.as_ref().err().map(|error| format!("{error:#}"));
    if let Err(failure) = record(engine, caller, &touched, name, &args, error.as_deref()).await {
        tracing::warn!("recording an MCP call: {failure:#}");
    }
    let (text, is_error) = match outcome {
        Ok(value) => (value.to_string(), false),
        Err(_) => (error.unwrap_or_default(), true),
    };
    Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
}

/// The outcome of a validated call. A change refused to Lumi by its effect
/// fails before any handler runs, so it is recorded like any failed call.
async fn run_call(
    engine: &Engine,
    caller: &Caller,
    name: &str,
    args: &Args,
    touched: &mut Touched,
) -> anyhow::Result<Value> {
    let ask = match caller {
        Caller::Lumi { ask, .. } => Some(ask),
        _ => None,
    };
    if let Caller::Lumi { user, ask } = caller {
        if let Some(sentence) = writer_caller::refusal(engine, *user, ask, name, args).await? {
            return Err(anyhow!(sentence));
        }
    }
    if let Some(sentence) = effects::refusal(&effects::effect(name), ask) {
        return Err(anyhow!(sentence));
    }
    // Boxed: each tool table's future is large, and held inline in a caller's
    // future it outgrew a 2 MiB thread stack on macOS.
    match caller {
        Caller::Run { run, issue } => {
            touched.workspace = Some(issue.workspace_id);
            touched.issue = Some(issue.id);
            Box::pin(run_tools::call(engine, run, issue, name, args)).await
        }
        Caller::Person { user } => {
            let actor = Actor {
                user: *user,
                lumi: None,
            };
            Box::pin(person_tools::call(engine, &actor, name, args, touched)).await
        }
        Caller::Lumi { user, ask } => {
            let actor = Actor {
                user: *user,
                lumi: Some(*ask),
            };
            Box::pin(person_tools::call(engine, &actor, name, args, touched)).await
        }
    }
}

/// One `mcp_calls` row for a call to a tool the caller has.
async fn record(
    engine: &Engine,
    caller: &Caller,
    touched: &Touched,
    tool: &str,
    args: &Args,
    error: Option<&str>,
) -> anyhow::Result<()> {
    let (kind, run, user, lumi_job) = match caller {
        Caller::Run { run, .. } => ("run", Some(run.id), None, None),
        Caller::Person { user } => ("person", None, Some(*user), None),
        Caller::Lumi { user, ask } => ("lumi", None, Some(*user), Some(ask.job)),
    };
    let mut arguments = args.to_json();
    if arguments.len() > RECORDED_ARGUMENTS_BYTES {
        let mut cut = RECORDED_ARGUMENTS_BYTES;
        while !arguments.is_char_boundary(cut) {
            cut -= 1;
        }
        arguments.truncate(cut);
    }
    let undo = touched
        .undo
        .as_ref()
        .filter(|_| error.is_none())
        .map(UndoCall::to_json);
    McpCallService::new(&engine.db)
        .record(NewMcpCall {
            workspace_id: touched.workspace,
            run_id: run,
            issue_id: touched.issue,
            user_id: user,
            lumi_job_id: lumi_job,
            caller: kind,
            tool,
            arguments: &arguments,
            error,
            undo: undo.as_deref(),
            artifact_id: touched.artifact.filter(|_| error.is_none()),
        })
        .await
}
