//! `/internal/{runs|jobs}/{id}/credential/sync`: a live run or Lumi job hands
//! over the sign-in its harness refreshed and takes the one another run
//! stored since. The body and the reply hold a sign-in: neither is logged,
//! and an error names a step, never a value.

use super::{authorize, fail, ApiResult, ApiState};
use crate::engine::LoginSync;
use crate::services::runner_jobs::IssuedLogin;
use crate::services::{RunService, RunnerJobService};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

/// One sync: the login the owner was issued, the version it holds, and the
/// sign-in its harness wrote since the last sync, if any.
#[derive(Deserialize)]
pub(super) struct SyncRequest {
    connector: String,
    row: Uuid,
    version: i64,
    #[serde(default)]
    entry: Option<Value>,
}

/// A run syncs only while it runs, and only the login it was issued at claim.
pub(super) async fn sync_run_login(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<SyncRequest>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let issued = RunService::new(&state.engine.db)
        .issued_login(id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some((status, issued)) = issued else {
        return Err(fail(StatusCode::NOT_FOUND, "no run with that id"));
    };
    sync(&state, &body, status == "running", issued).await
}

/// A Lumi job syncs on a run's terms; no other kind of job holds a login.
pub(super) async fn sync_job_login(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<SyncRequest>,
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
    sync(&state, &body, status == "running", issued).await
}

async fn sync(
    state: &ApiState,
    body: &SyncRequest,
    running: bool,
    issued: Option<String>,
) -> ApiResult<Value> {
    if !running || !was_issued(issued.as_deref(), &body.connector, body.row) {
        return Ok(Json(json!(LoginSync::default())));
    }
    let entry = body.entry.as_ref().filter(|entry| !entry.is_null());
    let synced = state
        .engine
        .sync_login(&body.connector, body.row, body.version, entry)
        .await
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "could not sync the login"))?;
    Ok(Json(json!(synced)))
}

/// Whether the login named is the one recorded at claim
/// (`credential_refresh`, `{connector, row}` as JSON text).
fn was_issued(issued: Option<&str>, connector: &str, row: Uuid) -> bool {
    issued
        .and_then(|issued| serde_json::from_str::<Value>(issued).ok())
        .is_some_and(|issued| {
            issued["connector"].as_str() == Some(connector)
                && issued["row"].as_str() == Some(row.to_string().as_str())
        })
}
