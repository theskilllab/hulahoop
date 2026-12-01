//! Internal HTTP API. This is the only door between the runner and the
//! database, which is what keeps the server the single SQLite writer.

use crate::engine::Engine;
use crate::memories::MemoryIndex;
use crate::model::*;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use hulahoop_core::memory::MEMORY_INDEX_BUDGET_TOKENS;
use hulahoop_core::runspec::{
    CheckoutInput, CommentInput, FileInput, IssueInput, Limits, ParentInput, PlanInput,
    PreviousReview, ProjectRepoInput, RunSpec,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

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
fn host_path(repo: &Repo, data_dir: &std::path::Path) -> std::path::PathBuf {
    hulahoop_core::contract::mirror_dir(data_dir, &repo.id)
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

/// The repositories of `project` that every run of it reads as reference
/// copies, oldest first: all of them when there are two or more, else none.
async fn project_repos(engine: &Engine, project: Option<Uuid>) -> anyhow::Result<Vec<Repo>> {
    let Some(project) = project else {
        return Ok(vec![]);
    };
    let repos: Vec<Repo> =
        sqlx::query_as("select * from repos where project_id = ? order by created_at, id")
            .bind(project)
            .fetch_all(&engine.db.pool)
            .await?;
    Ok(if repos.len() >= 2 { repos } else { vec![] })
}

/// The envelope's `project_repos`: what the runner needs to fetch each mirror
/// and keep its reference copy.
async fn project_repos_envelope(engine: &Engine, repos: &[Repo], own: Option<Uuid>) -> Vec<Value> {
    let mut entries = Vec::with_capacity(repos.len());
    for repo in repos {
        entries.push(json!({
            "repo_id": repo.id,
            "name": repo.name,
            "repo_path": host_path(repo, &engine.db.data_dir),
            "clone_url": clone_url(repo),
            "clone_token": clone_token(engine, repo).await,
            "base_bookmark": repo.base_bookmark,
            "own": Some(repo.id) == own,
        }));
    }
    entries
}

async fn clone_token(engine: &Engine, repo: &Repo) -> Option<String> {
    engine
        .repo_token(repo, &crate::github::TokenScope::clone())
        .await
}

pub fn router(state: Arc<ApiState>) -> Router {
    Router::new()
        .route("/internal/runs/claim", post(claim_run))
        .route("/internal/runner/capacity", post(report_capacity))
        .route("/internal/runs/{id}/spec", axum::routing::get(get_spec))
        .route("/internal/runs/{id}/heartbeat", post(heartbeat))
        .route(
            "/internal/runs/{id}/turn-result",
            axum::routing::get(turn_result),
        )
        .route("/internal/runs/{id}/events", post(append_event))
        // A live diff is capped by the runner at a byte limit; the body limit is
        // said here so the two cannot drift apart into a silent 413.
        .route(
            "/internal/runs/{id}/diff",
            post(live_diff).layer(axum::extract::DefaultBodyLimit::max(
                hulahoop_core::LIVE_DIFF_BODY_LIMIT,
            )),
        )
        // A completion is trimmed by the runner to limits in core; the body
        // limit is said from the same place so the two cannot drift apart.
        .route(
            "/internal/runs/{id}/complete",
            post(complete_run).layer(axum::extract::DefaultBodyLimit::max(
                hulahoop_core::COMPLETION_BODY_LIMIT,
            )),
        )
        .route(
            "/internal/runs/{id}/credential",
            post(refreshed_run_credential),
        )
        .route(
            "/internal/jobs/{id}/credential",
            post(refreshed_job_credential),
        )
        .route("/internal/jobs/claim", post(claim_job))
        .route("/internal/jobs/{id}/complete", post(complete_job))
        .route("/internal/repos/{id}/lock", post(lock_repo))
        .route("/internal/repos/{id}/unlock", post(unlock_repo))
        // The desktop fetches artifact bytes with its bearer token, so a download is
        // an authenticated read rather than a public URL.
        .route("/artifacts/{id}", axum::routing::get(artifact_bytes))
        .with_state(state)
}

fn authorize(state: &ApiState, headers: &HeaderMap) -> Result<(), StatusCode> {
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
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

fn fail(status: StatusCode, message: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message.to_string() })))
}

#[derive(Deserialize)]
struct ClaimRequest {
    #[serde(default)]
    runner_id: Option<String>,
    /// The room the runner has for another run. A runner that sends none
    /// takes the oldest queued run, as before runs shared the host.
    #[serde(default)]
    capacity: Option<crate::capacity::Capacity>,
}

#[derive(Serialize)]
struct RunEnvelope {
    run: Run,
    spec: Value,
    /// What the run is expected to take, so the runner keeps that much room
    /// for it while it runs.
    need: crate::capacity::Need,
}

#[derive(Deserialize)]
struct CapacityReport {
    capacity: crate::capacity::Capacity,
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
) -> ApiResult<Option<RunEnvelope>> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let runner_id = body
        .runner_id
        .unwrap_or_else(|| state.runner_id_default.clone());
    let run = state
        .engine
        .claim_run(&runner_id, body.capacity)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some((run, need)) = run else {
        return Ok(Json(None));
    };
    let (spec, memory) = build_spec(&state.engine, &run)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    // Only a claim counts as using the notes; a spec re-read must not.
    state
        .engine
        .record_memory_use(&memory)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(Some(RunEnvelope { run, spec, need })))
}

async fn get_spec(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let run = state
        .engine
        .run(id)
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
    Ok(Json(json!({ "ok": true, "status": status })))
}

/// What the run recorded through MCP's turn-result tools, read by the runner
/// when it names the turn's commit. All null when it recorded nothing.
async fn turn_result(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<crate::engine::TurnResult> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let result = state
        .engine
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
    Json(body): Json<crate::engine::RunCompletion>,
) -> ApiResult<Value> {
    authorize(&state, &headers).map_err(|s| fail(s, "bad token"))?;
    let run = match state.engine.complete_run(id, body).await {
        Ok(run) => run,
        Err(error) => {
            // The agent did its part; the server did not. Record what happened,
            // give the turn back so the next attempt is not charged for it, and
            // answer 200 so the runner stops retrying a request that cannot work.
            if let Ok(failed) = state.engine.run(id).await {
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
    let issued: Option<(String, Option<String>)> =
        sqlx::query_as("select status, credential_refresh from runs where id = ?")
            .bind(id)
            .fetch_optional(&state.engine.db.pool)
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
    let issued: Option<(String, String, Option<String>)> =
        sqlx::query_as("select kind, status, credential_refresh from runner_jobs where id = ?")
            .bind(id)
            .fetch_optional(&state.engine.db.pool)
            .await
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some((_, status, issued)) = issued.filter(|(kind, _, _)| kind == "lumi") else {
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
fn issued_refresh(credential: &crate::connectors::Credential) -> Option<String> {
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
    let job = state
        .engine
        .claim_job(request.lumi)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some(job) = job else {
        return Ok(Json(None));
    };
    let spec = match build_job_spec(&state.engine, &job).await {
        Ok(spec) => spec,
        Err(_) => {
            // Claiming already moved the job to running. Complete it so Lumi's
            // question gets an answer even when credential resolution fails.
            state
                .engine
                .complete_job(
                    job.id,
                    Value::Null,
                    Some(
                        "Runner job setup failed; check the repository and model connector".into(),
                    ),
                )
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
    let existing: Option<(String, String)> =
        sqlx::query_as("select holder, expires_at from repo_locks where repo_id = ?")
            .bind(id)
            .fetch_optional(&state.engine.db.pool)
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
    sqlx::query(
        "insert into repo_locks (repo_id, holder, acquired_at, expires_at) values (?, ?, ?, ?)
         on conflict(repo_id) do update set holder = excluded.holder, acquired_at = excluded.acquired_at, expires_at = excluded.expires_at",
    )
    .bind(id)
    .bind(&body.holder)
    .bind(now.to_rfc3339())
    .bind(expires.to_rfc3339())
    .execute(&state.engine.db.pool)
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
    sqlx::query("delete from repo_locks where repo_id = ?")
        .bind(id)
        .execute(&state.engine.db.pool)
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "ok": true })))
}

/// Everything the runner needs to execute one run, plus the `input.json` the
/// server writes for the agent. Building it here means the runner never reads
/// the database.
/// The run's own agent's newest earlier review of this task and the handover
/// that answers it. Keyed by agent identity, so it holds for any agent name.
async fn previous_review(engine: &Engine, run: &Run) -> anyhow::Result<Option<PreviousReview>> {
    let review: Option<Review> = sqlx::query_as(
        "select r.* from reviews r join runs rr on rr.id = r.reviewer_run_id
          where r.issue_id = ? and rr.agent_id = ? and rr.id != ? and r.created_at < ?
          order by r.created_at desc limit 1",
    )
    .bind(run.issue_id)
    .bind(run.agent_id)
    .bind(run.id)
    .bind(run.created_at)
    .fetch_optional(&engine.db.pool)
    .await?;
    let Some(review) = review else {
        return Ok(None);
    };
    let handover: Option<(Option<String>,)> = sqlx::query_as(
        "select summary from runs
          where issue_id = ? and agent_id != ? and status = 'succeeded'
            and created_at > ? and created_at < ?
          order by created_at desc limit 1",
    )
    .bind(run.issue_id)
    .bind(run.agent_id)
    .bind(review.created_at)
    .bind(run.created_at)
    .fetch_optional(&engine.db.pool)
    .await?;
    Ok(Some(PreviousReview {
        verdict: review.verdict,
        body: review.body,
        handover: handover.and_then(|(summary,)| summary).unwrap_or_default(),
    }))
}

async fn build_run_spec(engine: &Engine, run: &Run) -> anyhow::Result<Value> {
    Ok(build_spec(engine, run).await?.0)
}

/// `build_run_spec`, plus the memory index it shipped so the claim can record
/// the notes as used.
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn build_spec(engine: &Engine, run: &Run) -> anyhow::Result<(Value, MemoryIndex)> {
    let issue = engine.issue(run.issue_id).await?;
    // A run on a task with no repository has no checkout: the runner gives it an
    // empty scratch directory instead.
    let repo: Option<Repo> = match run.repo_id {
        Some(repo_id) => Some(
            sqlx::query_as("select * from repos where id = ?")
                .bind(repo_id)
                .fetch_one(&engine.db.pool)
                .await?,
        ),
        None => None,
    };
    let mut agent: Agent = sqlx::query_as("select * from agents where id = ?")
        .bind(run.agent_id)
        .fetch_one(&engine.db.pool)
        .await?;
    // The queued run owns the execution identity and its price snapshot.
    // Agent edits after dispatch affect only future runs.
    agent.adapter = run.adapter_snapshot.clone().unwrap_or(agent.adapter);
    agent.model = run.model.clone();
    // The choice made when the run was queued; `connector_id` becomes the
    // connector actually used once the run is claimed. Runs queued before the
    // choice had its own column still read it from `connector_id`.
    agent.connector = run.chosen_connector.clone().or(run.connector_id.clone());
    let (checkout_project, checkout_path) = match &repo {
        Some(repo) => {
            // A task attached to a repository before projects were required may
            // still have none; the repository's own project names the checkout.
            let project: Project = sqlx::query_as("select * from projects where id = ?")
                .bind(issue.project_id.unwrap_or(repo.project_id))
                .fetch_one(&engine.db.pool)
                .await?;
            // One checkout per task, shared by its turns. The runner derives the
            // same path from the project and the task itself; this one is for
            // the record.
            let path = hulahoop_core::contract::checkout_dir(
                &engine.db.data_dir,
                &project.id.to_string(),
                &issue.id,
            );
            (Some(project.id), path)
        }
        None => (
            None,
            hulahoop_core::contract::scratch_dir(&engine.db.data_dir, &run.id),
        ),
    };

    // The parent run carries the review body the next attempt has to answer.
    let parent = match run.parent_run_id {
        Some(parent_id) => {
            let parent_run: Option<Run> = sqlx::query_as("select * from runs where id = ?")
                .bind(parent_id)
                .fetch_optional(&engine.db.pool)
                .await?;
            match parent_run {
                Some(parent_run) => {
                    // The parent is usually the reviewer's own run (the turn
                    // before this one), so the review it wrote counts first; a
                    // review of the parent's work is the older way in.
                    let review: Option<Review> = sqlx::query_as(
                        "select * from reviews where reviewer_run_id = ? or reviewed_run_id = ?
                          order by reviewer_run_id = ? desc, created_at desc limit 1",
                    )
                    .bind(parent_run.id)
                    .bind(parent_run.id)
                    .bind(parent_run.id)
                    .fetch_optional(&engine.db.pool)
                    .await?;
                    // A reviewer's verdict is the handover when there is one. Any
                    // other turn hands over through the message it left behind, so
                    // the next agent reads what was decided instead of guessing.
                    let (verdict, body) = match review {
                        Some(review) => (review.verdict, review.body),
                        None => (
                            "handover".to_string(),
                            parent_run.summary.clone().unwrap_or_default(),
                        ),
                    };
                    // A review publishes no head; the work it read is the
                    // newest head the task has.
                    let head_bookmark = match parent_run.head_bookmark {
                        Some(head) => head,
                        None => engine.newest_head(issue.id).await?.unwrap_or_default(),
                    };
                    Some(ParentInput {
                        head_bookmark,
                        verdict,
                        body,
                    })
                }
                None => None,
            }
        }
        None => None,
    };

    // A question stays pinned until a run carries it. The status a task returns to
    // after an answer is the one it left, so the pin — not the status — is what
    // says this turn has a question and an answer to read.
    let blocked_answer = if let Some(pinned) = issue.pinned_comment_id {
        // The id is bound as a uuid, not as its text: sqlite stores these as blobs,
        // so a string never matches and the question reads as missing.
        let question: Option<(String, Option<Uuid>)> =
            sqlx::query_as("select body, run_id from comments where id = ?")
                .bind(pinned)
                .fetch_optional(&engine.db.pool)
                .await?;
        // The agent that asked is told so: it stopped part-way, and the answer
        // is its cue to carry on, not to begin the turn again.
        let asker: Option<(Uuid,)> = match question.as_ref().and_then(|(_, run)| *run) {
            Some(asking_run) => {
                sqlx::query_as("select agent_id from runs where id = ?")
                    .bind(asking_run)
                    .fetch_optional(&engine.db.pool)
                    .await?
            }
            None => None,
        };
        let own_question = asker.is_some_and(|(agent,)| agent == run.agent_id);
        let answer: Option<(String,)> = sqlx::query_as(
            "select body from comments where issue_id = ? and author_type = 'human' order by created_at desc limit 1",
        )
        .bind(issue.id)
        .fetch_optional(&engine.db.pool)
        .await?;
        match (question, answer) {
            (Some((question, _)), Some((answer,))) => Some(hulahoop_core::runspec::BlockedAnswer {
                question,
                answer,
                note: if own_question {
                    hulahoop_core::runspec::OWN_QUESTION_NOTE.to_string()
                } else {
                    String::new()
                },
            }),
            _ => None,
        }
    } else {
        None
    };

    // The pair is handed over once. A run that re-reads its spec after a runner
    // restart is rebuilt without it, which is the price of keeping the question in
    // the comments a person reads rather than on the run row.
    if blocked_answer.is_some() {
        sqlx::query("update issues set pinned_comment_id = null where id = ?")
            .bind(issue.id)
            .execute(&engine.db.pool)
            .await?;
    }

    // Committing is the app's act, so the run gets the app's token. An agent that
    // cannot log in produces nothing, so the adapter's own credential always
    // travels too: a token for the app, a login for the harness.
    let credential = {
        let adapter =
            hulahoop_core::Adapter::parse(&agent.adapter).unwrap_or(hulahoop_core::Adapter::Pi);
        let credential = engine
            .agent_credential(adapter, agent.connector.as_deref(), Some(&agent.model))
            .await?;
        record_credential(engine, run, &credential).await?;
        credential.to_spec()
    };
    // The agent's own token is an installation token for this run's repository,
    // read-only; the app's JWT stays in the runner's job payloads. A repo-less
    // run, or one GitHub would not mint for, gets none.
    let github_token = engine.agent_github_token(repo.as_ref()).await;
    record_sandbox(engine, run).await?;

    let skills = engine.skill_inputs(agent.id).await?;
    // The runner writes these into the checkout before the agent starts; a skill
    // that only exists inside input.json is advertised in the prompt but absent
    // from the path the prompt names.
    let skill_files = serde_json::to_value(&skills)?;
    let memory = engine
        .memory_index(&issue, &agent.name, MEMORY_INDEX_BUDGET_TOKENS)
        .await?;
    let siblings = project_repos(
        engine,
        issue
            .project_id
            .or(repo.as_ref().map(|repo| repo.project_id)),
    )
    .await?;

    let spec = RunSpec {
        run_id: run.id,
        issue_id: issue.id,
        attempt: run.attempt,
        issue: IssueInput {
            title: issue.title.clone(),
            body: issue.body.clone(),
            priority: issue.priority.clone(),
        },
        repo: repo.as_ref().map(|repo| hulahoop_core::runspec::RepoInput {
            name: repo.name.clone(),
            base_bookmark: repo.base_bookmark.clone(),
        }),
        checkout: CheckoutInput {
            path: checkout_path.clone(),
            base_bookmark: run.base_bookmark.clone(),
        },
        parent,
        previous_review: previous_review(engine, run).await?,
        blocked_answer,
        limits: Limits::default(),
        skills,
        memories: memory.notes.clone(),
        files: run_files(engine, issue.id).await?,
        project_files: run_project_files(engine, &issue, std::path::Path::new(&run.artifact_dir))
            .await?,
        comments: run_comments(engine, issue.id, run.id).await?,
        plan: run_plan(engine, issue.id).await?,
        pull_request: run_pull_request(engine, &issue, run).await,
        project_repos: siblings
            .iter()
            .map(|sibling| ProjectRepoInput {
                name: sibling.name.clone(),
                description: sibling.description.clone().unwrap_or_default(),
                path: hulahoop_core::contract::reference_dir(&engine.db.data_dir, &sibling.id),
                base_bookmark: sibling.base_bookmark.clone(),
                own: Some(sibling.id) == run.repo_id,
            })
            .collect(),
    }
    .truncate_text();
    // The run's own directory is already the run's to read; the artifact
    // store is not, so its files are named one by one.
    let store = engine.db.data_dir.join("artifacts");
    let reference_files: Vec<&std::path::PathBuf> = spec
        .files
        .iter()
        .chain(&spec.project_files)
        .map(|file| &file.path)
        .filter(|path| path.starts_with(&store))
        .collect();
    let reference_files = serde_json::to_value(&reference_files)?;

    let input_path = std::path::Path::new(&run.artifact_dir).join("input.json");
    spec.write(&input_path)?;
    let prompt_path = std::path::Path::new(&run.artifact_dir).join("prompt.md");
    let choose_from = engine.open_repository_choice(&issue).await?;
    let prompt = engine
        .compose_prompt(&agent, repo.is_some(), &choose_from, &memory.index)
        .await?;
    std::fs::write(&prompt_path, &prompt)?;

    // What the runner reads to find the repository. A repo-less run sends nulls
    // and `checkout: "none"`, which tells the runner to skip the clone, the
    // workspace, the checks, the diff and the push.
    let (repo_path, repo_clone_token, vcs, repo_id, repo_clone_url) = match &repo {
        Some(repo) => (
            json!(host_path(repo, &engine.db.data_dir)),
            json!(clone_token(engine, repo).await),
            json!(repo.vcs),
            json!(repo.id),
            json!(clone_url(repo)),
        ),
        None => (
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        ),
    };
    let checkout_mode = if repo.is_some() { "repo" } else { "none" };

    let envelope = json!({
        "run_id": run.id,
        "issue_id": issue.id,
        "attempt": run.attempt,
        "adapter": agent.adapter,
        "model": agent.model,
        "agent_name": agent.name,
        "prompt": prompt,
        "prompt_path": prompt_path,
        "input_path": input_path,
        "repo_path": repo_path,
        "clone_token": repo_clone_token,
        "vcs": vcs,
        "repo_id": repo_id,
        "checkout": checkout_mode,
        "checkout_path": checkout_path,
        "checkout_project_id": checkout_project,
        "clone_url": repo_clone_url,
        "base_bookmark": run.base_bookmark,
        "base_revision": run.base_revision,
        // The bookmark the task lands on. A rework starts from the previous head,
        // and the runner moves that work onto the newest base before the turn.
        "repo_base_bookmark": repo.as_ref().map(|repo| repo.base_bookmark.clone()),
        "github_token": github_token,
        "sandbox": engine.sandbox_mode(),
        // What this adapter authenticates with: a key in the environment or the
        // credentials file the CLI wrote. Empty when nothing is stored, so the run
        // falls back to whatever the machine's own login gives it.
        "credential": credential,
        "artifact_dir": run.artifact_dir,
        // What the sandbox shows read-only beyond the run's own trees: the
        // task's files and its project's, which live in the artifact store.
        "reference_files": reference_files,
        // Every repository of the project, read through its reference copy.
        "project_repos": project_repos_envelope(engine, &siblings, run.repo_id).await,
        "data_dir": engine.db.data_dir,
        "skills": skill_files,
        "memories": memory.notes.clone(),
        // A commit is named by the title its turn gave through `name_commit`;
        // the task's title is the fallback for a turn that gave none.
        "issue": { "key": issue.issue_key, "title": commit_title(&issue.title) },
        // The connector, opened server-side, travels only on this authenticated
        // channel: the runner needs it to act, the desktop never sees it.
        "caller_role": "run",
        // The address GitHub rewrites into a link to the bot user needs both
        // halves; either missing means the commit keeps the plain app address.
        "commit_app_id": engine.commit_identity().await?.0,
        "commit_app_slug": engine.commit_identity().await?.1,
        "commit_agent_name": agent.name,
        "timeout_minutes": hulahoop_core::AGENT_WALL_CLOCK_MINUTES,
        "diff_line_limit": hulahoop_core::DIFF_LINE_LIMIT,
        "prompt_revision": engine.prompt_revision(&prompt),
        // The run's only credential for the MCP endpoint. Not part of `RunSpec`,
        // so it never reaches `input.json`; the runner hands it to the agent
        // as `HULAHOOP_MCP_TOKEN`.
        "mcp_token": crate::mcp::run_token(engine, run.id).await?,
        // The `hulahoop` skill the runner hands Pi and Claude Code beside the
        // token. Like the token, it stays out of `input.json`.
        "tools_skill": crate::skills::TOOLS_SKILL,
    });
    Ok((envelope, memory))
}

/// What GitHub says is wrong with the task's pull request. Best effort: a
/// GitHub outage costs the run this section, never the claim.
async fn run_pull_request(
    engine: &Engine,
    issue: &Issue,
    run: &Run,
) -> Option<hulahoop_core::runspec::PullRequestInput> {
    let (repo_id, number) = (run.repo_id?, issue.pr_number?);
    match engine.pull_request_feedback(repo_id, number).await {
        Ok(feedback) => feedback,
        Err(error) => {
            tracing::warn!(issue = %issue.id, "pull request feedback unavailable: {error:#}");
            None
        }
    }
}

/// Write down what a run was given, once, at its first claim: the billing a
/// cost report reads, the connector its plan usage counts against (none when
/// the run fell back to the host login), and the credential the run page
/// shows. A re-read spec must resolve to the same
/// billing, or the run would be billed as one thing and paid as another.
/// The run row says what the spec told the runner, so the card can warn while the
/// sandbox is off even before the runner reports its own fingerprint.
async fn record_sandbox(engine: &Engine, run: &Run) -> anyhow::Result<()> {
    sqlx::query("update runs set sandbox = ? where id = ? and status = 'running'")
        .bind(engine.sandbox_mode())
        .bind(run.id)
        .execute(&engine.db.pool)
        .await?;
    Ok(())
}

async fn record_credential(
    engine: &Engine,
    run: &Run,
    credential: &crate::connectors::Credential,
) -> anyhow::Result<()> {
    let billing = credential.billing();
    if run
        .billing_source
        .as_deref()
        .is_some_and(|previous| previous != billing)
    {
        anyhow::bail!("run credential billing source changed after claim");
    }
    // Every claim issues the login it builds, so only that one can be handed
    // back: a re-claim after the row was replaced issues the new row.
    sqlx::query("update runs set credential_refresh = ? where id = ?")
        .bind(issued_refresh(credential))
        .bind(run.id)
        .execute(&engine.db.pool)
        .await?;
    if run.billing_source.is_some() {
        return Ok(());
    }
    let used = credential
        .entry
        .filter(|_| !credential.is_empty())
        .map(|entry| entry.id);
    sqlx::query(
        "update runs set billing_source = ?, connector_id = ?, credential_source = ?
          where id = ? and status = 'running' and billing_source is null",
    )
    .bind(billing)
    .bind(used)
    .bind(credential.source())
    .bind(run.id)
    .execute(&engine.db.pool)
    .await?;
    Ok(())
}

/// The task's files, as paths into the artifact store the runner can read.
async fn run_files(engine: &Engine, issue_id: Uuid) -> anyhow::Result<Vec<FileInput>> {
    Ok(engine
        .issue_files(issue_id)
        .await?
        .iter()
        .map(|artifact| FileInput {
            id: artifact.id,
            title: artifact.title.clone(),
            filename: artifact.filename.clone(),
            path: engine.artifact_path(artifact),
        })
        .collect())
}

/// The artifacts of the task's project, as paths the run can read: each file
/// an artifact holds, where the artifact store keeps it, and each document's
/// text written into the run's own directory. A task's own files and plan are
/// not repeated here. A task without a project has none.
async fn run_project_files(
    engine: &Engine,
    issue: &crate::model::Issue,
    run_dir: &std::path::Path,
) -> anyhow::Result<Vec<FileInput>> {
    let Some(project) = issue.project_id else {
        return Ok(Vec::new());
    };
    let artifacts: Vec<crate::model::Artifact> = sqlx::query_as(
        "select * from artifacts where project_id = ? and issue_id is null order by created_at, id",
    )
    .bind(project)
    .fetch_all(&engine.db.pool)
    .await?;
    let mut out = Vec::new();
    for artifact in artifacts {
        if !artifact.content.trim().is_empty() {
            let directory = run_dir.join("project");
            let path = directory.join(format!("{}.md", artifact.id));
            // Best effort: a document that cannot be written is left out, and
            // the run goes on with the rest.
            if std::fs::create_dir_all(&directory).is_ok()
                && std::fs::write(&path, &artifact.content).is_ok()
            {
                out.push(FileInput {
                    id: artifact.id,
                    title: artifact.title.clone(),
                    filename: format!("{}.md", artifact.title),
                    path,
                });
            }
        }
        let files = engine.artifact_files(artifact.id).await?;
        if files.is_empty() && !artifact.filename.is_empty() {
            out.push(FileInput {
                id: artifact.id,
                title: artifact.title.clone(),
                filename: artifact.filename.clone(),
                path: engine.artifact_path(&artifact),
            });
        }
        for file in files {
            out.push(FileInput {
                id: file.id,
                title: artifact.title.clone(),
                path: engine.artifact_file_path(&file),
                filename: file.filename,
            });
        }
    }
    Ok(out)
}

/// The task's plan artifact, read at claim time so a person's edit is what the
/// next turn gets.
pub(crate) async fn run_plan(engine: &Engine, issue_id: Uuid) -> anyhow::Result<Option<PlanInput>> {
    let plan = engine.issue_plan(issue_id).await?;
    // A plan a person cleared is no plan: it would be binding and say nothing.
    Ok(plan
        .filter(|plan| !plan.content.trim().is_empty())
        .map(|plan| PlanInput {
            id: plan.id,
            title: plan.title,
            author: plan.author,
            updated_at: plan.updated_at.to_rfc3339(),
            content: plan.content,
        }))
}

/// What people and Lumi said since the previous turn on this task started.
/// Agent comments are left out: the parent run already hands its message
/// over, and server notes describe the app, not the work. The most recent
/// comments win when there are many, and they read oldest first.
pub(crate) async fn run_comments(
    engine: &Engine,
    issue_id: Uuid,
    run_id: Uuid,
) -> anyhow::Result<Vec<CommentInput>> {
    let since: Option<String> = sqlx::query_scalar(
        "select started_at from runs
          where issue_id = ? and id <> ? and started_at is not null
          order by julianday(started_at) desc limit 1",
    )
    .bind(issue_id)
    .bind(run_id)
    .fetch_optional(&engine.db.pool)
    .await?
    .flatten();
    let rows: Vec<(String, Option<String>, String, String)> = sqlx::query_as(
        "select author_type, author_id, body, created_at from comments
          where issue_id = ?
            and (author_type = 'human' or author_id = 'lumi')
            and julianday(created_at) > coalesce(julianday(?), 0)
          order by julianday(created_at) desc, rowid desc limit ?",
    )
    .bind(issue_id)
    .bind(since)
    .bind(hulahoop_core::runspec::MAX_RUN_COMMENTS as i64)
    .fetch_all(&engine.db.pool)
    .await?;
    let mut comments = Vec::with_capacity(rows.len());
    for (author_type, author_id, body, created_at) in rows.into_iter().rev() {
        comments.push(CommentInput {
            author: engine
                .author_name(&author_type, author_id.as_deref())
                .await?,
            body,
            created_at,
        });
    }
    Ok(comments)
}

#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn build_job_spec(engine: &Engine, job: &RunnerJob) -> anyhow::Result<Value> {
    let repo: Repo = sqlx::query_as("select * from repos where id = ?")
        .bind(job.repo_id)
        .fetch_one(&engine.db.pool)
        .await?;
    let checkout_path = engine
        .db
        .data_dir
        .join("checkouts")
        .join("jobs")
        .join(job.id.to_string());
    let payload: Value = serde_json::from_str(&job.payload).unwrap_or(Value::Null);

    // A pull request needs the story a reviewer reads: what the issue asked for,
    // what the suite proves, and what the reviewer said, plus the app token that
    // lets the push and the API call be made as the app.
    let pull_request = if job.kind == "watch_checks" {
        Some(json!({
            "number": payload.get("number"),
            "sha": payload.get("sha"),
            "app_token": engine.github_token().await?,
        }))
    } else if job.kind == "review_pr" {
        Some(json!({
            "number": payload.get("number"),
            "verdict": payload.get("verdict"),
            "body": payload.get("body"),
            "app_token": engine.github_token().await?,
        }))
    } else if job.kind == "open_pr" {
        let run_id = payload
            .get("run_id")
            .and_then(|v| v.as_str())
            .and_then(|id| Uuid::parse_str(id).ok());
        match run_id {
            Some(run_id) => {
                let run: Option<Run> = sqlx::query_as("select * from runs where id = ?")
                    .bind(run_id)
                    .fetch_optional(&engine.db.pool)
                    .await?;
                let issue: Option<crate::model::Issue> = match run.as_ref() {
                    Some(run) => {
                        sqlx::query_as("select * from issues where id = ?")
                            .bind(run.issue_id)
                            .fetch_optional(&engine.db.pool)
                            .await?
                    }
                    None => None,
                };
                let review: Option<String> = match run.as_ref() {
                    Some(run) => {
                        sqlx::query_scalar::<_, String>(
                            "select body from reviews where reviewed_run_id = ? order by created_at desc limit 1",
                        )
                        .bind(run.id)
                        .fetch_optional(&engine.db.pool)
                        .await?
                    }
                    None => None,
                };
                let body = match issue.as_ref() {
                    Some(issue) => Some(match engine.merge_order_note(issue.id).await? {
                        Some(note) => format!("{note}\n---\n\n{}", issue.body),
                        None => issue.body.clone(),
                    }),
                    None => None,
                };
                Some(json!({
                    "run_id": run_id,
                    "number": issue.as_ref().and_then(|i| i.pr_number),
                    "branch": issue
                        .as_ref()
                        .and_then(|i| i.pr_branch.clone())
                        .or_else(|| {
                            run.as_ref().map(|r| {
                                format!("hulahoop/issue-{}-attempt-{}", r.issue_id, r.attempt)
                            })
                        }),
                    "head_revision": run.as_ref().and_then(|r| r.head_revision.clone()),
                    "attempt": run.as_ref().map(|r| r.attempt),

                    "title": issue.as_ref().map(|i| i.title.clone()),
                    "body": body,
                    "summary": run.as_ref().and_then(|r| r.summary.clone()),
                    "review": review,
                    "app_token": engine.github_token().await?,
                }))
            }
            None => None,
        }
    } else {
        None
    };

    // Lumi uses the same stored connector resolution as a normal agent run.
    // Credentials are added to the runner spec at claim time, never persisted in
    // the job payload (which also contains the person's question).
    let credential = if job.kind == "lumi" {
        let adapter =
            hulahoop_core::Adapter::parse(payload["adapter"].as_str().unwrap_or_default())
                .ok_or_else(|| anyhow::anyhow!("unknown Lumi adapter"))?;
        let credential = engine
            .agent_credential(adapter, None, payload["model"].as_str())
            .await?;
        sqlx::query("update runner_jobs set credential_refresh = ? where id = ?")
            .bind(issued_refresh(&credential))
            .bind(job.id)
            .execute(&engine.db.pool)
            .await?;
        Some(credential.to_spec())
    } else {
        None
    };

    Ok(json!({
        "job_id": job.id,
        "credential": credential,
        "kind": job.kind,
        "payload": payload,
        "repo_path": host_path(&repo, &engine.db.data_dir),
        "clone_url": clone_url(&repo),
        "clone_token": clone_token(engine, &repo).await,
        "repo_id": repo.id,
        "vcs": repo.vcs,
        "remote_url": repo.remote_url,
        "checkout_path": checkout_path,
        "artifact_dir": engine.db.data_dir.join("jobs").join(job.id.to_string()),
        "data_dir": engine.db.data_dir,
        "base_bookmark": repo.base_bookmark,
        // Whether a fetch keeps this repository's reference copy, or drops it.
        "reference": !project_repos(engine, Some(repo.project_id)).await?.is_empty(),
        // A fetch never moves the base back behind the revision recorded here: a
        // merge without a pull request records its head before the remote has it.
        "base_revision": repo.base_revision,
        "issue_id": job.issue_id,
        "caller_role": "job",
        "sandbox": engine.sandbox_mode(),
        "pull_request": pull_request,
    }))
}

/// Name, type and path of what `id` serves: one of an artifact's files, or an
/// older artifact row that holds a single file itself.
async fn artifact_download(
    engine: &crate::engine::Engine,
    id: Uuid,
) -> anyhow::Result<(String, String, std::path::PathBuf)> {
    if let Ok(file) = engine.artifact_file(id).await {
        let path = engine.artifact_file_path(&file);
        return Ok((file.filename, file.mime, path));
    }
    let artifact = engine.artifact(id).await?;
    let path = engine.artifact_path(&artifact);
    Ok((artifact.filename, artifact.mime, path))
}

/// The bytes behind an artifact row. The token travels in the query string because
/// a browser download cannot set a header, and the file is served as an attachment.
async fn artifact_bytes(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<Uuid>,
    Query(params): Query<std::collections::HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    // Any signed-in user may read an artifact with a header. The `?token=` form
    // ends up in logs and history, so it only accepts the machine credential.
    let authenticator = crate::auth::Authenticator::new(state.engine.clone(), state.token.clone());
    let allowed = match crate::auth::bearer(&headers) {
        "" => authenticator.is_server_token(params.get("token").map_or("", String::as_str)),
        header => matches!(authenticator.resolve(header).await, Ok(Some(_))),
    };
    if !allowed {
        return (StatusCode::UNAUTHORIZED, "the token is missing or wrong").into_response();
    }
    let Ok((filename, mime, path)) = artifact_download(&state.engine, id).await else {
        return (StatusCode::NOT_FOUND, "no such artifact").into_response();
    };
    let Ok(bytes) = std::fs::read(&path) else {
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

#[cfg(test)]
mod tests;
