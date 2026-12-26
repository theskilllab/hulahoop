//! Internal HTTP API. This is the only door between the runner and the
//! database, which is what keeps the server the single SQLite writer.

use crate::capacity::rooms::Claimed;
use crate::capacity::{Capacity, Need};
use crate::connectors::Credential;
use crate::engine::Engine;
use crate::engine::{RunCompletion, TurnResult};
use crate::model::*;
use crate::services::runner_jobs::IssuedLogin;
use crate::services::{MemoryService, RepoService, RunService, RunnerJobService};
use artifacts::artifact_bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::DefaultBodyLimit;
use axum::extract::{Path, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing;
use axum::routing::post;
use axum::{Json, Router};
use hulahoop_core::contract;
use job_spec::build_job_spec;
use room::{heartbeat_room, ClaimAnswer, RoomGrant};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use spec::{build_run_spec, build_spec};
#[cfg(test)]
pub(crate) use spec_parts::run_comments;
pub(crate) use spec_parts::run_plan;
use std::fmt::Display;
use std::path;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

mod artifacts;
pub(crate) mod blocked_answer;
mod job_spec;
mod login_sync;
mod missing_key;
mod part_of;
mod refused_report;
mod repository;
pub(crate) mod returned;
pub(crate) mod room;
mod spec;
mod spec_parts;
mod started_by;
mod sub_tasks_input;
mod update;

pub struct ApiState {
    pub engine: Arc<Engine>,
    pub token: String,
    pub runner_id_default: String,
}

/// The url a repository is cloned from. Every repository works from a clone
/// Hulahoop owns, so one without a url cannot run; the runner says so when it
/// is handed `null` here.
pub(crate) fn clone_url(repo: &Repo) -> Option<String> {
    repo.remote_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
}

/// Where a run finds the repository it works from: the mirror under the data
/// directory, cloned from the repository's url and fetched by the runner. A
/// checkout the user works in is never touched. The mirror also keeps a private
/// clone possible: the server mints a token scoped to that one repository and
/// hands it to the runner.
fn host_path(repo: &Repo, data_dir: &path::Path) -> PathBuf {
    contract::mirror_dir(data_dir, &repo.id)
}

/// A task title as a commit subject: its first line, at most 72 characters.
fn commit_title(title: &str) -> String {
    title
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(72)
        .collect()
}

pub fn router(state: Arc<ApiState>) -> Router {
    Router::new()
        .route("/internal/runs/claim", post(claim_run))
        .route("/internal/runner/capacity", post(report_capacity))
        .route("/internal/runs/{id}/spec", routing::get(get_spec))
        .route("/internal/runs/{id}/heartbeat", post(heartbeat))
        .route("/internal/runs/{id}/turn-result", routing::get(turn_result))
        .route("/internal/runs/{id}/events", post(append_event))
        // A live diff is capped by the runner at a byte limit; the body limit is
        // said here so the two cannot drift apart into a silent 413.
        .route(
            "/internal/runs/{id}/diff",
            post(live_diff).layer(DefaultBodyLimit::max(hulahoop_core::LIVE_DIFF_BODY_LIMIT)),
        )
        // A completion is trimmed by the runner to limits in core; the body
        // limit is said from the same place so the two cannot drift apart.
        .route(
            "/internal/runs/{id}/complete",
            post(complete_run).layer(DefaultBodyLimit::max(hulahoop_core::COMPLETION_BODY_LIMIT)),
        )
        .route(
            "/internal/runs/{id}/credential",
            post(refreshed_run_credential),
        )
        .route(
            "/internal/jobs/{id}/credential",
            post(refreshed_job_credential),
        )
        .route(
            "/internal/runs/{id}/credential/sync",
            post(login_sync::sync_run_login),
        )
        .route(
            "/internal/jobs/{id}/credential/sync",
            post(login_sync::sync_job_login),
        )
        .route("/internal/jobs/claim", post(claim_job))
        .route(
            "/internal/jobs/{id}/complete",
            // A first fetch reports the base's whole line of commits.
            post(complete_job).layer(DefaultBodyLimit::max(hulahoop_core::COMPLETION_BODY_LIMIT)),
        )
        .route("/internal/repos/{id}/lock", post(lock_repo))
        .route("/internal/repos/{id}/unlock", post(unlock_repo))
        // The desktop fetches artifact bytes with its bearer token, so a download is
        // an authenticated read rather than a public URL.
        .route("/artifacts/{id}", routing::get(artifact_bytes))
        .merge(update::routes())
        .with_state(state)
}

fn authorize(state: &ApiState, headers: &HeaderMap) -> Result<(), StatusCode> {
    let provided = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    // Constant-time compare: the token is the only thing between a run and the
    // ability to claim arbitrary work.
    if same_token(&state.token, provided) {
        Ok(())
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

/// Compares a presented token with the server's in constant time, so how long
/// a wrong guess takes says nothing about how close it was. Shared by the
/// runner API and the GraphQL WebSocket's `connection_init`.
pub(crate) fn same_token(expected: &str, provided: &str) -> bool {
    let expected = expected.as_bytes();
    let provided = provided.as_bytes();
    let mut diff = u8::from(expected.len() != provided.len());
    for index in 0..expected.len().max(provided.len()) {
        let a = *expected.get(index).unwrap_or(&0);
        let b = *provided.get(index).unwrap_or(&0);
        diff |= a ^ b;
    }
    diff == 0
}

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<Value>)>;

fn fail(status: StatusCode, message: impl Display) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message.to_string() })))
}

#[derive(Deserialize)]
struct ClaimRequest {
    #[serde(default)]
    runner_id: Option<String>,
    /// The room the runner has for another run. A runner that sends none
    /// takes the oldest queued run, as before runs shared the host.
    #[serde(default)]
    capacity: Option<Capacity>,
    /// The runner starts runs light and asks for build room on their behalf;
    /// a runner that does not say is served as before.
    #[serde(default)]
    rooms: bool,
}

#[derive(Serialize)]
struct RunEnvelope {
    run: Run,
    spec: Value,
    /// What the run is expected to take, so the runner keeps that much room
    /// for it while it runs.
    need: Need,
}

#[derive(Deserialize)]
struct CapacityReport {
    capacity: Capacity,
}

/// The room a runner has while it takes nothing: every slot is taken, so it
/// does not claim, but the Tasks page and the waiting runs still hear from it.
async fn report_capacity(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<CapacityReport>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    state
        .engine
        .report_capacity(&body.capacity)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "ok": true })))
}
#[derive(Serialize)]
struct JobEnvelope {
    job: RunnerJob,
    spec: Value,
}

async fn claim_run(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<ClaimRequest>,
) -> ApiResult<Option<ClaimAnswer>> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let Some(_claiming) = state.engine.claiming().await else {
        return Ok(Json(None));
    };
    let runner_id = body
        .runner_id
        .unwrap_or_else(|| state.runner_id_default.clone());
    let claimed = state
        .engine
        .claim(&runner_id, body.capacity, body.rooms)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let (run, need) = match claimed {
        None => return Ok(Json(None)),
        Some(Claimed::Room { run_id, need }) => {
            let room = RoomGrant { run_id, need };
            return Ok(Json(Some(ClaimAnswer::Room { room })));
        }
        Some(Claimed::Run(run, need)) => (run, need),
    };
    let (spec, memory) = match build_spec(&state.engine, &run).await {
        Ok(built) => built,
        Err(error) => {
            let Some(reason) = missing_key::refusal(&error) else {
                return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, error));
            };
            state
                .engine
                .fail_before_start(run.id, &reason)
                .await
                .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
            return Ok(Json(None));
        }
    };
    // Only a claim counts as using the notes; a spec re-read must not.
    MemoryService::new(&state.engine.db)
        .record_use(&memory)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let envelope = RunEnvelope { run, spec, need };
    Ok(Json(Some(ClaimAnswer::Run(Box::new(envelope)))))
}

async fn get_spec(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let run = RunService::new(&state.engine.db)
        .get(id)
        .await
        .map_err(|e| fail(StatusCode::NOT_FOUND, e))?;
    if !run.status_enum().is_live() {
        return Err(fail(StatusCode::CONFLICT, "run has already finished"));
    }
    let spec = build_run_spec(&state.engine, &run)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(spec))
}

#[derive(Deserialize)]
struct HeartbeatRequest {
    pid: Option<i64>,
    pgid: Option<i64>,
}

async fn heartbeat(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<HeartbeatRequest>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    // The run's status goes back, so a runner stops a run the server has
    // cancelled or declared dead instead of working on in its checkout.
    let status = state
        .engine
        .heartbeat(id, body.pid, body.pgid)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let mut reply = json!({ "ok": true, "status": status });
    if let Some(room) = heartbeat_room(&state.engine, id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        reply["room"] = room;
    }
    Ok(Json(reply))
}

/// What the run recorded through MCP's turn-result tools, read by the runner
/// when it names the turn's commit. All null when it recorded nothing.
async fn turn_result(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<TurnResult> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let result = RunService::new(&state.engine.db)
        .turn_result(id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(result.unwrap_or_default()))
}

#[derive(Deserialize)]
struct LiveDiffRequest {
    patch: String,
}

/// The working diff of a run in progress, reported by the runner whenever it
/// changed. Kept beside the run's artifacts and passed on to watchers.
async fn live_diff(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<LiveDiffRequest>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    state
        .engine
        .record_live_diff(id, &body.patch)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct EventRequest {
    kind: String,
    payload: Value,
}

async fn append_event(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<EventRequest>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    state
        .engine
        .append_event(id, &body.kind, body.payload)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "ok": true })))
}

async fn complete_run(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Result<Json<RunCompletion>, JsonRejection>,
) -> Response {
    if let Err(status) = authorize(&state, &headers) {
        return fail(status, "bad token").into_response();
    }
    match body {
        Ok(Json(body)) => finish_run(&state, id, body).await.into_response(),
        Err(rejection) => refused_report::refuse(&state.engine, id, rejection).await,
    }
}

/// Ends the run with the report its runner sent.
async fn finish_run(state: &ApiState, id: Uuid, body: RunCompletion) -> ApiResult<Value> {
    let run = match state.engine.complete_run(id, body).await {
        Ok(run) => run,
        Err(error) => {
            // The agent did its part; the server did not. Record what happened,
            // give the turn back so the next attempt is not charged for it, and
            // answer 200 so the runner stops retrying a request that cannot work.
            if let Ok(failed) = RunService::new(&state.engine.db).get(id).await {
                let _ = state
                    .engine
                    .finish_server_error(failed.issue_id, failed.agent_id, &error.to_string(), id)
                    .await;
            }
            return Ok(Json(serde_json::json!({ "run": serde_json::Value::Null })));
        }
    };
    Ok(Json(
        json!({ "run": { "id": run.id.to_string(), "status": run.status } }),
    ))
}

/// An OAuth login the harness refreshed during a run, handed back by the
/// runner. The entry is a secret: it is sealed and never logged.
#[derive(Deserialize)]
struct RefreshedCredential {
    connector: String,
    row: Uuid,
    entry: Value,
}

/// A run hands back only while it runs, and only the login it was issued at
/// claim (`runs.credential_refresh`): the connector and the row both match.
async fn refreshed_run_credential(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<RefreshedCredential>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let issued = RunService::new(&state.engine.db)
        .issued_login(id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some((status, issued)) = issued else {
        return Err(fail(StatusCode::NOT_FOUND, "no run with that id"));
    };
    store_refreshed(&state.engine, &body, status == "running", issued).await
}

/// A Lumi job hands back on the same terms as a run.
async fn refreshed_job_credential(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<RefreshedCredential>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let issued = RunnerJobService::new(&state.engine.db)
        .issued_login(id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some(IssuedLogin {
        status,
        credential_refresh: issued,
        ..
    }) = issued.filter(|job| job.kind == "lumi")
    else {
        return Err(fail(StatusCode::NOT_FOUND, "no Lumi job with that id"));
    };
    store_refreshed(&state.engine, &body, status == "running", issued).await
}

/// Store a handed-back login when its owner is still running and it is the
/// login the owner was issued; otherwise answer `{stored: false}`.
async fn store_refreshed(
    engine: &Engine,
    body: &RefreshedCredential,
    running: bool,
    issued: Option<String>,
) -> ApiResult<Value> {
    let issued = issued.and_then(|issued| serde_json::from_str::<Value>(&issued).ok());
    let matches = issued.is_some_and(|issued| {
        issued["connector"].as_str() == Some(body.connector.as_str())
            && issued["row"].as_str() == Some(body.row.to_string().as_str())
    });
    if !running || !matches {
        return Ok(Json(json!({ "stored": false })));
    }
    let stored = engine
        .store_refreshed_oauth(&body.connector, body.row, &body.entry)
        .await
        .map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({ "stored": stored })))
}

/// What a hand-back must match: the connector and row of the login a run or a
/// Lumi job was given, or null when it was given nothing to refresh.
fn issued_refresh(credential: &Credential) -> Option<String> {
    credential
        .refresh
        .as_ref()
        .map(|refresh| json!({ "connector": refresh.connector, "row": refresh.row }).to_string())
}

#[derive(Deserialize)]
struct ClaimJobRequest {
    #[serde(default)]
    lumi: bool,
}

async fn claim_job(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(request): Json<ClaimJobRequest>,
) -> ApiResult<Option<JobEnvelope>> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let Some(_claiming) = state.engine.claiming().await else {
        return Ok(Json(None));
    };
    let job = RunnerJobService::new(&state.engine.db)
        .claim(request.lumi)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some(job) = job else {
        return Ok(Json(None));
    };
    let spec = match build_job_spec(&state.engine, &job).await {
        Ok(spec) => spec,
        Err(error) => {
            // Claiming already moved the job to running. Complete it so Lumi's
            // question gets an answer even when credential resolution fails.
            let reason = missing_key::refusal(&error).unwrap_or_else(|| {
                "Runner job setup failed; check the repository and model connector".into()
            });
            state
                .engine
                .complete_job(job.id, Value::Null, Some(reason))
                .await
                .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
            return Ok(Json(None));
        }
    };
    Ok(Json(Some(JobEnvelope { job, spec })))
}

#[derive(Deserialize)]
struct JobCompleteRequest {
    #[serde(default)]
    result: Value,
    #[serde(default)]
    error: Option<String>,
}

async fn complete_job(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<JobCompleteRequest>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    state
        .engine
        .complete_job(id, body.result, body.error)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct LockRequest {
    holder: String,
    #[serde(default)]
    ttl_seconds: Option<i64>,
}

async fn lock_repo(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<LockRequest>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let ttl = body.ttl_seconds.unwrap_or(600);
    let now = chrono::Utc::now();
    let expires = now + chrono::Duration::seconds(ttl);
    let repos = RepoService::new(&state.engine.db);
    let existing = repos
        .lock(id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if let Some((holder, expires_at)) = existing {
        let expired = chrono::DateTime::parse_from_rfc3339(&expires_at)
            .map(|t| t < now)
            .unwrap_or(true);
        if !expired && holder != body.holder {
            return Err(fail(
                StatusCode::CONFLICT,
                format!("repo is locked by {holder} until {expires_at}"),
            ));
        }
    }
    repos
        .set_lock(id, &body.holder, &now.to_rfc3339(), &expires.to_rfc3339())
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(
        json!({ "ok": true, "expires_at": expires.to_rfc3339() }),
    ))
}

async fn unlock_repo(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    RepoService::new(&state.engine.db)
        .unlock(id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests;
