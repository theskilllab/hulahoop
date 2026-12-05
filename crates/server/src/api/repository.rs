//! What a run is told about its repository's environment and commands, and
//! the endpoint through which a run records them where nothing is recorded
//! yet.

use super::{authorize, fail, ApiResult, ApiState};
use crate::db::Db;
use crate::model::Repo;
use crate::services::repos::fill;
use crate::services::{RepoService, RunService};
use anyhow::Result;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

/// The envelope's `repository` section: the environment the repository
/// records, its two commands, and, while either the environment or the
/// commands are not recorded yet, the files the runner is to send back from
/// the checkout (`fill_from`). `null` for a run with no repository.
pub(super) fn section(repo: Option<&Repo>) -> Value {
    let Some(repo) = repo else {
        return Value::Null;
    };
    let mut section = json!({
        "environment": repo.environment,
        "setup_command": repo.setup_command,
        "format_command": repo.format_command,
    });
    if repo.environment.is_none() || repo.commands_recorded_at.is_none() {
        section["fill_from"] = json!(fill::FILL_FROM);
    }
    section
}

/// [`section`] with what the repository records for its runs' tools: the
/// approved folders (`tool_folders`, each `{path, on_path}`) and the cache
/// variable names (`cache_variables`). Each is left out while it is empty,
/// which the runner reads as none.
pub(super) async fn section_for_run(db: &Db, repo: Option<&Repo>) -> Result<Value> {
    let mut section = section(repo);
    let Some(repo) = repo else {
        return Ok(section);
    };
    let folders: Vec<Value> = RepoService::new(db)
        .tool_folders(repo.id)
        .await?
        .into_iter()
        .filter(|folder| folder.state == "approved")
        .map(|folder| json!({ "path": folder.path, "on_path": folder.on_path }))
        .collect();
    if !folders.is_empty() {
        section["tool_folders"] = json!(folders);
    }
    let names: Vec<&str> = repo.cache_variables.lines().collect();
    if !names.is_empty() {
        section["cache_variables"] = json!(names);
    }
    Ok(section)
}

/// What a run found at its checkout: the environment it detected, and the
/// files the envelope's `fill_from` named, by path. A file that is not in the
/// checkout is left out.
#[derive(Deserialize)]
pub(super) struct Found {
    environment: String,
    #[serde(default)]
    files: HashMap<String, String>,
}

/// `POST /internal/runs/{id}/repository`: records what the run found where
/// the repository records nothing yet, and replies with what is recorded now
/// (`environment`, `setup_command`, `format_command`). What is already
/// recorded is kept, whether a person set it or a run that posted first.
pub(super) async fn record(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<Found>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let db = &state.engine.db;
    let run = RunService::new(db)
        .find(id)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "no run with that id"))?;
    let Some(repo_id) = run.repo_id else {
        return Err(fail(StatusCode::BAD_REQUEST, "this run has no repository"));
    };
    if body.environment.trim().is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "no environment named"));
    }
    let repos = RepoService::new(db);
    let recorded = async {
        repos
            .record_environment(repo_id, &body.environment, run.id)
            .await?;
        repos
            .record_commands(repo_id, &fill::commands_from(&body.files), run.id)
            .await?;
        repos.get(repo_id).await
    }
    .await
    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({
        "environment": recorded.environment,
        "setup_command": recorded.setup_command,
        "format_command": recorded.format_command,
    })))
}
