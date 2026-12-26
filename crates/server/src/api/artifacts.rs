//! Artifact download: the bytes behind an artifact's file.

use super::ApiState;
use crate::auth;
use crate::auth::Authenticator;
use crate::engine::Engine;
use crate::services::ArtifactService;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

/// Name, type and path of what `id` serves: one of an artifact's files. A
/// file migrated from before 0030, or stored as a plain upload, shares its
/// artifact's id, so an artifact's old download link still works.
async fn artifact_download(engine: &Engine, id: Uuid) -> anyhow::Result<(String, String, PathBuf)> {
    let artifacts = ArtifactService::new(&engine.db);
    let file = artifacts.file(id).await?;
    let path = artifacts.file_path(&file);
    Ok((file.filename, file.mime, path))
}

/// The bytes behind an artifact row. The token travels in the query string because
/// a browser download cannot set a header, and the file is served as an attachment.
pub(super) async fn artifact_bytes(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<Uuid>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    // Any signed-in user may read an artifact with a header. The `?token=` form
    // ends up in logs and history, so it only accepts the machine credential.
    let authenticator = Authenticator::new(state.engine.clone(), state.token.clone());
    let allowed = match auth::bearer(&headers) {
        "" => authenticator.is_server_token(params.get("token").map_or("", String::as_str)),
        header => matches!(authenticator.resolve(header).await, Ok(Some(_))),
    };
    if !allowed {
        return (StatusCode::UNAUTHORIZED, "the token is missing or wrong").into_response();
    }
    let Ok((filename, mime, path)) = artifact_download(&state.engine, id).await else {
        return (StatusCode::NOT_FOUND, "no such artifact").into_response();
    };
    let Ok(bytes) = fs::read(&path) else {
        return (
            StatusCode::GONE,
            format!("{filename} is registered but its file is gone"),
        )
            .into_response();
    };
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        mime.parse()
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    if let Ok(value) = HeaderValue::from_str(&format!(
        "attachment; filename=\"{}\"",
        filename.replace('"', "")
    )) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}
