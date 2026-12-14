//! `/internal/update`: what an update would cut off, and the hold it takes on
//! the queue while it swaps the binary.

use super::{authorize, fail, ApiResult, ApiState};
use crate::engine::UpdateStatus;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing;
use axum::{Json, Router};
use serde_json::Value;
use std::sync::Arc;

/// The update routes, for [`super::router`] to merge.
pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/internal/update", routing::get(status))
        .route("/internal/update/hold", routing::post(hold).delete(release))
}

async fn status(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> ApiResult<UpdateStatus> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let status = state
        .engine
        .update_status()
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(status))
}

async fn hold(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> ApiResult<UpdateStatus> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let status = state
        .engine
        .hold_for_update()
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(status))
}

async fn release(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    state
        .engine
        .release_update_hold()
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(StatusCode::NO_CONTENT)
}
