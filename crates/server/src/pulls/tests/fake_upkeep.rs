//! The fake GitHub's side of the two pull request actions: the compare call,
//! the workflow runs of a commit, reading one run, re-running a run's failed jobs and updating
//! a pull request's branch. Each counts what it was asked and can be told to
//! refuse.

use super::{authorized, Shared};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{Duration as Span, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;

/// What the fake answers instead of doing the thing.
#[derive(Clone)]
pub(crate) struct Refusal {
    pub(crate) status: u16,
    pub(crate) message: String,
    /// Sent with `x-ratelimit-remaining: 0`, as GitHub marks a primary
    /// rate limit.
    pub(crate) rate_limited: bool,
}

impl Refusal {
    pub(crate) fn new(status: u16, message: &str) -> Self {
        Self {
            status,
            message: message.to_string(),
            rate_limited: false,
        }
    }

    pub(crate) fn rate_limited(status: u16, message: &str) -> Self {
        Self {
            rate_limited: true,
            ..Self::new(status, message)
        }
    }
}

/// The state of the five routes.
#[derive(Default)]
pub(crate) struct Upkeep {
    /// How far each head is behind its base; a head not listed is unknown
    /// to GitHub and answers 404.
    pub(crate) behind: HashMap<String, i64>,
    pub(crate) compares: usize,
    pub(crate) compare_refusal: Option<Refusal>,
    /// The workflow runs of each head commit, as GitHub lists them.
    pub(crate) workflow_runs: HashMap<String, Vec<Value>>,
    pub(crate) run_listings: usize,
    pub(crate) listing_refusal: Option<Refusal>,
    /// How often a workflow run was read on its own.
    pub(crate) run_reads: usize,
    pub(crate) run_read_refusal: Option<Refusal>,
    /// The run ids whose failed jobs were asked to run again, in order.
    pub(crate) reruns: Vec<i64>,
    /// Refusals by run id.
    pub(crate) rerun_refusals: HashMap<i64, Refusal>,
    /// `(number, body)` of each accepted update of a branch.
    pub(crate) updates: Vec<(i64, Value)>,
    /// Every update asked, accepted or not.
    pub(crate) update_asks: usize,
    pub(crate) update_refusal: Option<Refusal>,
    /// GitHub accepts the update and the head stays where it was.
    pub(crate) head_stays: bool,
}

/// A completed or running workflow run of `head`.
pub(crate) fn workflow_run(id: i64, head: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({
        "id": id,
        "name": "CI",
        "head_sha": head,
        "status": status,
        "conclusion": conclusion,
        "run_attempt": 1,
    })
}

/// The head a branch has once the fake has merged its base into it.
pub(crate) fn updated(head: &str) -> String {
    format!("{head}-updated")
}

fn refuse(refusal: &Refusal) -> Response {
    let status = StatusCode::from_u16(refusal.status).unwrap();
    let body = Json(json!({ "message": refusal.message }));
    if refusal.rate_limited {
        let reset = (Utc::now() + Span::minutes(5)).timestamp();
        (
            status,
            [
                ("x-ratelimit-remaining", "0".to_string()),
                ("x-ratelimit-reset", reset.to_string()),
            ],
            body,
        )
            .into_response()
    } else {
        (status, body).into_response()
    }
}

fn not_found() -> Response {
    refuse(&Refusal::new(404, "Not Found"))
}

async fn compare(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, basehead)): UrlPath<(String, String, String)>,
) -> Response {
    if !authorized(&headers) {
        return not_found();
    }
    let mut fake = fake.lock().unwrap();
    fake.upkeep.compares += 1;
    if let Some(refusal) = &fake.upkeep.compare_refusal {
        return refuse(refusal);
    }
    let head = basehead.split("...").nth(1).unwrap_or_default();
    match fake.upkeep.behind.get(head) {
        Some(behind) => (
            StatusCode::OK,
            Json(json!({ "status": "behind", "behind_by": behind, "ahead_by": 1 })),
        )
            .into_response(),
        None => not_found(),
    }
}

async fn workflow_runs(
    State(fake): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&headers) {
        return not_found();
    }
    let mut fake = fake.lock().unwrap();
    fake.upkeep.run_listings += 1;
    if let Some(refusal) = &fake.upkeep.listing_refusal {
        return refuse(refusal);
    }
    let page: usize = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let runs = match (page, query.get("head_sha")) {
        (1, Some(head)) => fake
            .upkeep
            .workflow_runs
            .get(head)
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    (
        StatusCode::OK,
        Json(json!({ "total_count": runs.len(), "workflow_runs": runs })),
    )
        .into_response()
}

/// One workflow run, found by its id among the runs of every head.
async fn one_workflow_run(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, id)): UrlPath<(String, String, i64)>,
) -> Response {
    if !authorized(&headers) {
        return not_found();
    }
    let mut fake = fake.lock().unwrap();
    fake.upkeep.run_reads += 1;
    if let Some(refusal) = &fake.upkeep.run_read_refusal {
        return refuse(refusal);
    }
    let found = fake
        .upkeep
        .workflow_runs
        .values()
        .flatten()
        .find(|run| run["id"] == id)
        .cloned();
    match found {
        Some(run) => (StatusCode::OK, Json(run)).into_response(),
        None => not_found(),
    }
}

async fn rerun_failed_jobs(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, id)): UrlPath<(String, String, i64)>,
) -> Response {
    if !authorized(&headers) {
        return not_found();
    }
    let mut fake = fake.lock().unwrap();
    if let Some(refusal) = fake.upkeep.rerun_refusals.get(&id) {
        return refuse(refusal);
    }
    fake.upkeep.reruns.push(id);
    // GitHub answers 201 with no body.
    StatusCode::CREATED.into_response()
}

async fn update_branch(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, number)): UrlPath<(String, String, i64)>,
    Json(body): Json<Value>,
) -> Response {
    if !authorized(&headers) {
        return not_found();
    }
    let mut fake = fake.lock().unwrap();
    fake.upkeep.update_asks += 1;
    if let Some(refusal) = &fake.upkeep.update_refusal {
        return refuse(refusal);
    }
    let Some(head) = fake
        .pulls
        .iter()
        .find(|p| p["number"] == number)
        .and_then(|p| p["head"]["sha"].as_str().map(str::to_string))
    else {
        return not_found();
    };
    if body["expected_head_sha"]
        .as_str()
        .is_some_and(|expected| expected != head)
    {
        return refuse(&Refusal::new(
            422,
            "expected head sha didn't match current head ref.",
        ));
    }
    fake.upkeep.updates.push((number, body));
    if !fake.upkeep.head_stays {
        let moved = updated(&head);
        fake.upkeep.behind.insert(moved.clone(), 0);
        if let Some(pull) = fake.pulls.iter_mut().find(|p| p["number"] == number) {
            pull["head"]["sha"] = json!(moved);
            pull["updated_at"] = json!(Utc::now().to_rfc3339());
        }
    }
    (
        StatusCode::ACCEPTED,
        Json(json!({ "message": "Updating pull request branch.", "url": "" })),
    )
        .into_response()
}

/// The five routes, added to the fake GitHub's router.
pub(super) fn routes(router: Router<Shared>) -> Router<Shared> {
    router
        .route("/repos/{owner}/{repo}/compare/{basehead}", get(compare))
        .route("/repos/{owner}/{repo}/actions/runs", get(workflow_runs))
        .route(
            "/repos/{owner}/{repo}/actions/runs/{id}",
            get(one_workflow_run),
        )
        .route(
            "/repos/{owner}/{repo}/actions/runs/{id}/rerun-failed-jobs",
            post(rerun_failed_jobs),
        )
        .route(
            "/repos/{owner}/{repo}/pulls/{number}/update-branch",
            put(update_branch),
        )
}
