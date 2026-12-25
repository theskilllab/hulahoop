//! A fake GitHub on localhost stands in for the real one: each test gets its
//! own, and its own engine pointed at it, so tests never share a base URL.

use super::reading::reviewers_to_ask_again;
use super::upkeep::AskedNow;
use super::*;
use crate::db;
use crate::db::Db;
use crate::engine::{Engine, RunCompletion};
use crate::github::GithubError;
use crate::gql;
use crate::gql::testing::schema_as_owner;
use crate::services::pull_requests::CachedPull;
use crate::services::{IssueService, PullRequestService};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing;
use axum::routing::{delete, get, put};
use axum::Json;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::time;
use uuid::Uuid;

mod ci_state;
mod conflict_check;
pub(crate) mod fake_upkeep;
mod rate_limit_text;
mod rerun_wait;
mod upkeep;

pub(crate) const GOOD: &str = "github_pat_goodtoken1234";
const ME: &str = "rez";

#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) pulls: Vec<Value>,
    reviews: HashMap<i64, Vec<Value>>,
    pub(crate) checks: HashMap<String, Vec<Value>>,
    statuses: HashMap<String, Value>,
    posted_reviews: Vec<Value>,
    merges: Vec<Value>,
    refuse_reviews: bool,
    refuse_merges: bool,
    /// Pull requests GitHub answers with a server error for.
    pub(crate) broken: Vec<i64>,
    /// Branches still on GitHub.
    branches: Vec<String>,
    /// How often each pull request was read on its own.
    pub(crate) pull_reads: HashMap<i64, usize>,
    /// Reviewers asked again: `(number, logins)`.
    asked_again: Vec<(i64, Value)>,
    /// Annotations by check run id.
    annotations: HashMap<i64, Vec<Value>>,
    /// GraphQL review threads, as GitHub returns them.
    threads: Vec<Value>,
    /// GraphQL answers with a server error.
    graphql_broken: bool,
    /// Replaces the REST review comments when set.
    rest_comments: Option<Vec<Value>>,
    /// Compare, workflow runs, re-runs and branch updates.
    pub(crate) upkeep: fake_upkeep::Upkeep,
}

pub(crate) type Shared = Arc<Mutex<Fake>>;
type Reply = (StatusCode, Json<Value>);

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == format!("Bearer {GOOD}"))
}

fn refused(status: StatusCode, message: &str) -> Reply {
    (status, Json(json!({ "message": message })))
}

fn known(owner: &str, repo: &str) -> bool {
    owner == "acme" && repo == "widgets"
}

async fn user(headers: HeaderMap) -> Reply {
    if !authorized(&headers) {
        return refused(StatusCode::UNAUTHORIZED, "Bad credentials");
    }
    (
        StatusCode::OK,
        Json(json!({ "login": ME, "name": "Rez", "avatar_url": "https://avatars/rez" })),
    )
}

async fn repo(headers: HeaderMap, UrlPath((owner, name)): UrlPath<(String, String)>) -> Reply {
    if !authorized(&headers) || !known(&owner, &name) {
        return refused(StatusCode::NOT_FOUND, "Not Found");
    }
    (
        StatusCode::OK,
        Json(json!({
            "full_name": format!("{owner}/{name}"),
            "permissions": { "pull": true, "push": true },
            "allow_merge_commit": true,
            "allow_squash_merge": true,
            "allow_rebase_merge": false,
        })),
    )
}

async fn pulls(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((owner, name)): UrlPath<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Reply {
    if !authorized(&headers) || !known(&owner, &name) {
        return refused(StatusCode::NOT_FOUND, "Not Found");
    }
    let fake = fake.lock().unwrap();
    let state = query.get("state").map(String::as_str).unwrap_or("open");
    let page: usize = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    if page > 1 {
        return (StatusCode::OK, Json(json!([])));
    }
    let listed: Vec<Value> = fake
        .pulls
        .iter()
        .filter(|p| state == "all" || p["state"] == state)
        .map(|p| {
            // The listing leaves the line counts and the conflict check
            // out, as GitHub's does.
            let mut p = p.clone();
            if let Some(object) = p.as_object_mut() {
                object.remove("additions");
                object.remove("deletions");
                object.remove("changed_files");
                object.remove("mergeable");
            }
            p
        })
        .collect();
    (StatusCode::OK, Json(Value::Array(listed)))
}

async fn pull(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, number)): UrlPath<(String, String, i64)>,
) -> Reply {
    if !authorized(&headers) {
        return refused(StatusCode::NOT_FOUND, "Not Found");
    }
    let mut fake = fake.lock().unwrap();
    *fake.pull_reads.entry(number).or_default() += 1;
    if fake.broken.contains(&number) {
        return refused(StatusCode::INTERNAL_SERVER_ERROR, "Server Error");
    }
    match fake.pulls.iter().find(|p| p["number"] == number) {
        Some(p) => (StatusCode::OK, Json(p.clone())),
        None => refused(StatusCode::NOT_FOUND, "Not Found"),
    }
}

async fn files(UrlPath((_, _, _)): UrlPath<(String, String, i64)>) -> Reply {
    (
        StatusCode::OK,
        Json(json!([{
            "filename": "src/lib.rs", "status": "modified", "additions": 1, "deletions": 0,
            "patch": "@@ -1,1 +1,2 @@\n fn a() {}\n+fn b() {}"
        }])),
    )
}

async fn reviews(
    State(fake): State<Shared>,
    UrlPath((_, _, number)): UrlPath<(String, String, i64)>,
) -> Reply {
    let fake = fake.lock().unwrap();
    let list = fake.reviews.get(&number).cloned().unwrap_or_default();
    (StatusCode::OK, Json(Value::Array(list)))
}

async fn post_review(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, number)): UrlPath<(String, String, i64)>,
    Json(body): Json<Value>,
) -> Reply {
    if !authorized(&headers) {
        return refused(StatusCode::UNAUTHORIZED, "Bad credentials");
    }
    let mut fake = fake.lock().unwrap();
    if fake.refuse_reviews {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(
                json!({ "message": "Unprocessable Entity", "errors": ["Review cannot be submitted"] }),
            ),
        );
    }
    fake.posted_reviews
        .push(json!({ "number": number, "body": body }));
    let state = match body["event"].as_str() {
        Some("APPROVE") => "APPROVED",
        _ => "CHANGES_REQUESTED",
    };
    fake.reviews.entry(number).or_default().push(json!({
        "user": { "login": ME }, "state": state, "body": body["body"],
        "submitted_at": "2026-01-02T00:00:00Z"
    }));
    (StatusCode::OK, Json(json!({ "id": 1, "state": state })))
}

async fn comments(
    State(fake): State<Shared>,
    UrlPath((_, _, _)): UrlPath<(String, String, i64)>,
) -> Reply {
    if let Some(rest) = fake.lock().unwrap().rest_comments.clone() {
        return (StatusCode::OK, Json(json!(rest)));
    }
    (
        StatusCode::OK,
        Json(json!([{
            "id": 7, "path": "src/lib.rs", "line": 2, "side": "RIGHT", "body": "nice",
            "user": { "login": "octo" }, "created_at": "2026-01-01T00:00:00Z"
        }])),
    )
}

async fn merge(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, number)): UrlPath<(String, String, i64)>,
    Json(body): Json<Value>,
) -> Reply {
    if !authorized(&headers) {
        return refused(StatusCode::UNAUTHORIZED, "Bad credentials");
    }
    let mut fake = fake.lock().unwrap();
    if fake.refuse_merges {
        return refused(
            StatusCode::METHOD_NOT_ALLOWED,
            "Pull Request is not mergeable",
        );
    }
    let head = fake
        .pulls
        .iter()
        .find(|p| p["number"] == number)
        .map(|p| p["head"]["sha"].clone());
    if body
        .get("sha")
        .is_some_and(|sha| Some(sha) != head.as_ref())
    {
        return refused(
            StatusCode::CONFLICT,
            "Head branch was modified. Review and try the merge again.",
        );
    }
    fake.merges.push(json!({ "number": number, "body": body }));
    if let Some(p) = fake.pulls.iter_mut().find(|p| p["number"] == number) {
        // GitHub moves `updated_at` on a merge, past any listing read before it.
        p["updated_at"] = json!((chrono::Utc::now() + chrono::Duration::seconds(5)).to_rfc3339());
        p["state"] = json!("closed");
        p["merged"] = json!(true);
        p["merged_at"] = json!("2026-01-03T00:00:00Z");
        p["merge_commit_sha"] = json!("feedfacecafe0123456789");
    }
    (
        StatusCode::OK,
        Json(json!({ "merged": true, "sha": "feedfacecafe0123456789" })),
    )
}

async fn branch(
    State(fake): State<Shared>,
    UrlPath((_, _, branch)): UrlPath<(String, String, String)>,
) -> Reply {
    if fake.lock().unwrap().branches.contains(&branch) {
        (
            StatusCode::OK,
            Json(json!({ "ref": format!("refs/heads/{branch}") })),
        )
    } else {
        refused(StatusCode::NOT_FOUND, "Not Found")
    }
}

async fn delete_branch(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, branch)): UrlPath<(String, String, String)>,
) -> StatusCode {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED;
    }
    let mut fake = fake.lock().unwrap();
    let before = fake.branches.len();
    fake.branches.retain(|b| b != &branch);
    if fake.branches.len() < before {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    }
}

async fn ask_again(
    State(fake): State<Shared>,
    headers: HeaderMap,
    UrlPath((_, _, number)): UrlPath<(String, String, i64)>,
    Json(body): Json<Value>,
) -> Reply {
    if !authorized(&headers) {
        return refused(StatusCode::UNAUTHORIZED, "Bad credentials");
    }
    let mut fake = fake.lock().unwrap();
    fake.asked_again.push((number, body["reviewers"].clone()));
    (StatusCode::CREATED, Json(json!({ "number": number })))
}

async fn check_runs(
    State(fake): State<Shared>,
    UrlPath((_, _, sha)): UrlPath<(String, String, String)>,
) -> Reply {
    let fake = fake.lock().unwrap();
    let runs = fake.checks.get(&sha).cloned().unwrap_or_default();
    (
        StatusCode::OK,
        Json(json!({ "total_count": runs.len(), "check_runs": runs })),
    )
}

async fn annotations(
    State(fake): State<Shared>,
    UrlPath((_, _, id)): UrlPath<(String, String, i64)>,
) -> Reply {
    let fake = fake.lock().unwrap();
    let list = fake.annotations.get(&id).cloned().unwrap_or_default();
    (StatusCode::OK, Json(json!(list)))
}

async fn graphql(State(fake): State<Shared>, Json(_body): Json<Value>) -> Reply {
    let fake = fake.lock().unwrap();
    if fake.graphql_broken {
        return refused(StatusCode::BAD_GATEWAY, "Bad Gateway");
    }
    (
        StatusCode::OK,
        Json(json!({ "data": { "repository": { "pullRequest": {
                "reviewThreads": { "nodes": fake.threads }
            } } } })),
    )
}

async fn status(
    State(fake): State<Shared>,
    UrlPath((_, _, sha)): UrlPath<(String, String, String)>,
) -> Reply {
    let fake = fake.lock().unwrap();
    let status = fake
        .statuses
        .get(&sha)
        .cloned()
        .unwrap_or(json!({ "state": "pending", "statuses": [] }));
    (StatusCode::OK, Json(status))
}

async fn fake_github(fake: Shared) -> String {
    let app = axum::Router::new()
        .route("/user", get(user))
        .route("/repos/{owner}/{repo}", get(repo))
        .route("/repos/{owner}/{repo}/pulls", get(pulls))
        .route("/repos/{owner}/{repo}/pulls/{number}", get(pull))
        .route("/repos/{owner}/{repo}/pulls/{number}/files", get(files))
        .route(
            "/repos/{owner}/{repo}/pulls/{number}/reviews",
            get(reviews).post(post_review),
        )
        .route(
            "/repos/{owner}/{repo}/pulls/{number}/comments",
            get(comments),
        )
        .route(
            "/repos/{owner}/{repo}/pulls/{number}/requested_reviewers",
            routing::post(ask_again),
        )
        .route("/repos/{owner}/{repo}/pulls/{number}/merge", put(merge))
        .route("/repos/{owner}/{repo}/git/ref/heads/{*branch}", get(branch))
        .route(
            "/repos/{owner}/{repo}/git/refs/heads/{*branch}",
            delete(delete_branch),
        )
        .route(
            "/repos/{owner}/{repo}/commits/{sha}/check-runs",
            get(check_runs),
        )
        .route("/repos/{owner}/{repo}/commits/{sha}/status", get(status))
        .route(
            "/repos/{owner}/{repo}/check-runs/{id}/annotations",
            get(annotations),
        )
        .route("/graphql", routing::post(graphql));
    let app = fake_upkeep::routes(app).with_state(fake);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

pub(crate) fn pull_json(number: i64, author: &str, sha: &str) -> Value {
    json!({
        "number": number,
        "title": format!("Pull {number}"),
        "html_url": format!("https://github.com/acme/widgets/pull/{number}"),
        "state": "open",
        "draft": false,
        "merged": false,
        "merged_at": null,
        "closed_at": null,
        "mergeable": true,
        "body": "What it does",
        "user": { "login": author, "avatar_url": null },
        "head": {
            "ref": format!("hul-{number}"),
            "sha": sha,
            "repo": { "full_name": "acme/widgets" },
        },
        "base": { "ref": "main" },
        "additions": 3,
        "deletions": 1,
        "changed_files": 1,
        "requested_reviewers": [],
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": chrono::Utc::now().to_rfc3339(),
    })
}

pub(crate) struct World {
    pub(crate) engine: Arc<Engine>,
    pub(crate) fake: Shared,
    pub(crate) repo: Uuid,
    pub(crate) workspace: Uuid,
    pub(crate) project: Uuid,
    directory: PathBuf,
}

pub(crate) async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-pulls-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, locked) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Widgets',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'widgets','https://github.com/acme/widgets.git','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'locked','git@github.com:acme/locked.git','1',?)")
            .bind(locked).bind(project).bind(now + chrono::Duration::seconds(1)).execute(&db.pool).await.unwrap();

    let fake: Shared = Arc::default();
    let base = fake_github(fake.clone()).await;
    let mut engine = Engine::new(db);
    engine.github_api = base;
    World {
        engine: Arc::new(engine),
        fake,
        repo,
        workspace,
        project,
        directory,
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

impl World {
    /// An approving review from someone else, so the gate opens.
    fn approve(&self, number: i64) {
        self.fake.lock().unwrap().reviews.insert(
            number,
            vec![json!({ "user": { "login": "octo" }, "state": "APPROVED" })],
        );
    }

    /// A run of this task, `queued` or `running`, with its artifacts in the
    /// world's directory.
    pub(crate) async fn run(&self, issue: Uuid, status: &str) -> Uuid {
        let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
        let now = Utc::now();
        let artifacts = self.directory.join(format!("run-{run}"));
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(agent).bind(self.workspace).bind(format!("builder-{agent}")).bind(now).bind(now)
                .execute(&self.engine.db.pool).await.unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt',?,?,'model-x',?)")
                .bind(run).bind(issue).bind(self.repo).bind(agent)
                .bind(artifacts.to_string_lossy().to_string()).bind(status).bind(now)
                .execute(&self.engine.db.pool).await.unwrap();
        run
    }

    pub(crate) async fn task(&self, status: &str, pr_number: i64) -> Uuid {
        let id = Uuid::now_v7();
        let now = Utc::now();
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, pr_number, created_at, updated_at) values (?,?,?,?, 'WID-1',1,'Task',?,?,?,?)")
                .bind(id).bind(self.workspace).bind(self.project).bind(self.repo)
                .bind(status).bind(pr_number).bind(now).bind(now)
                .execute(&self.engine.db.pool).await.unwrap();
        id
    }

    async fn status_of(&self, issue: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(issue)
            .await
            .unwrap()
            .status
    }
}

#[tokio::test]
async fn a_token_is_checked_and_what_it_cannot_do_is_listed() {
    let world = world().await;
    let engine = &world.engine;

    let refused = engine.set_github_token("ghp_wrongwrongwrong").await;
    let message = refused.unwrap_err().to_string();
    assert!(message.contains("Bad credentials"), "{message}");
    assert!(
        !message.contains("ghp_wrong"),
        "the token leaked: {message}"
    );
    assert!(engine.github_account().await.unwrap().is_none());

    let account = engine.set_github_token(GOOD).await.unwrap();
    assert_eq!(account.login, ME);
    assert_eq!(account.name.as_deref(), Some("Rez"));
    assert_eq!(account.token_hint, "github_pat_…1234");
    assert_eq!(account.problems, vec!["cannot see acme/locked".to_string()]);
    assert_eq!(engine.github_account().await.unwrap(), Some(account));

    // The token is sealed, never stored as written.
    let stored: String = sqlx::query_scalar("select secret_ciphertext from personal_tokens")
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(!stored.contains(GOOD));

    assert!(engine.clear_github_token().await.unwrap());
    assert!(engine.github_account().await.unwrap().is_none());
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn a_sync_fills_the_cache_with_review_and_ci_state_and_links_tasks() {
    let world = world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls = vec![
            pull_json(1, "hulahoop-dev[bot]", "sha1"),
            pull_json(2, "octo", "sha2"),
            pull_json(3, ME, "sha3"),
        ];
        fake.pulls[1]["requested_reviewers"] = json!([{ "login": ME }]);
        fake.reviews.insert(
            1,
            vec![
                json!({ "user": { "login": "octo" }, "state": "CHANGES_REQUESTED" }),
                json!({ "user": { "login": "octo" }, "state": "COMMENTED" }),
                json!({ "user": { "login": "octo" }, "state": "APPROVED" }),
            ],
        );
        fake.checks.insert(
            "sha1".into(),
            vec![json!({ "name": "ci", "status": "completed", "conclusion": "success" })],
        );
        fake.checks.insert(
            "sha2".into(),
            vec![json!({ "name": "ci", "status": "completed", "conclusion": "failure" })],
        );
        fake.checks.insert(
            "sha3".into(),
            vec![json!({ "name": "ci", "status": "in_progress", "conclusion": null })],
        );
    }
    let issue = world.task("in_review", 1).await;
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();

    let all = world
        .engine
        .pull_requests(PullRequestFilter::Open)
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    let first = all.iter().find(|p| p.number == 1).unwrap();
    assert_eq!(first.review_state, ReviewState::Approved);
    assert_eq!(first.ci_state, CiState::Passing);
    assert!(first.by_agent);
    assert_eq!(first.issue_id, Some(issue));
    assert_eq!(
        first.additions, 3,
        "line counts come from the pull request itself"
    );
    assert_eq!(first.repo_name, "acme/widgets");
    assert_eq!(first.id.as_str(), format!("{}#1", world.repo));
    let second = all.iter().find(|p| p.number == 2).unwrap();
    assert_eq!(second.ci_state, CiState::Failing);
    assert!(second.review_requested_from_me);
    assert!(!second.by_agent);
    let third = all.iter().find(|p| p.number == 3).unwrap();
    assert_eq!(third.ci_state, CiState::Running);

    let numbers = |list: Vec<PullRequest>| list.iter().map(|p| p.number).collect::<Vec<_>>();
    let mut review = numbers(
        world
            .engine
            .pull_requests(PullRequestFilter::NeedsMyReview)
            .await
            .unwrap(),
    );
    review.sort();
    assert_eq!(review, vec![2]);
    assert_eq!(
        numbers(
            world
                .engine
                .pull_requests(PullRequestFilter::Mine)
                .await
                .unwrap()
        ),
        vec![3]
    );
    assert_eq!(
        numbers(
            world
                .engine
                .pull_requests(PullRequestFilter::ByAgents)
                .await
                .unwrap()
        ),
        vec![1]
    );
    assert_eq!(
        numbers(
            world
                .engine
                .pull_requests(PullRequestFilter::FailingCi)
                .await
                .unwrap()
        ),
        vec![2]
    );
    assert_eq!(
        PullRequestService::new(&world.engine.db)
            .open_count()
            .await
            .unwrap(),
        3
    );
    assert!(world
        .engine
        .pull_requests_synced_at()
        .await
        .unwrap()
        .is_some());
    // The repository the token cannot reach is a problem, not a failure.
    assert_eq!(
        world
            .engine
            .pull_request_sync_problems()
            .await
            .unwrap()
            .len(),
        1,
    );
    assert!(world.engine.pull_request_sync_problems().await.unwrap()[0].contains("acme/locked"));

    // Through GraphQL, the task link resolves.
    let schema = gql::build_schema(world.engine.clone());
    let response = schema
            .execute("{ pullRequests(filter: BY_AGENTS) { number byAgent reviewState ciState issue { key status } liveRun { id } } openPullRequestCount }")
            .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    assert_eq!(data["pullRequests"][0]["issue"]["status"], "in_review");
    assert_eq!(data["pullRequests"][0]["reviewState"], "APPROVED");
    assert_eq!(data["openPullRequestCount"], 3);
}

/// The cached conflict check of each pull request, by number.
async fn conflicts(world: &World) -> HashMap<i64, MergeableState> {
    world
        .engine
        .pull_requests(PullRequestFilter::Open)
        .await
        .unwrap()
        .into_iter()
        .map(|pull| (pull.number, pull.mergeable))
        .collect()
}

#[tokio::test]
async fn a_sync_records_conflicts_with_the_base_branch() {
    let world = world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls = vec![
            pull_json(1, "octo", "sha1"),
            pull_json(2, "octo", "sha2"),
            pull_json(3, "octo", "sha3"),
        ];
        fake.pulls[1]["mergeable"] = json!(false);
        fake.pulls[2]["mergeable"] = Value::Null;
    }
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(
        conflicts(&world).await,
        HashMap::from([
            (1, MergeableState::Clean),
            (2, MergeableState::Conflicting),
            (3, MergeableState::Unknown),
        ])
    );

    let schema = gql::build_schema(world.engine.clone());
    let response = schema
        .execute("{ pullRequests(filter: OPEN) { number mergeable } }")
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    let conflicting = data["pullRequests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pull| pull["number"] == 2)
        .unwrap();
    assert_eq!(conflicting["mergeable"], "CONFLICTING");

    // Nothing changed: a known answer is not asked again, an unknown one
    // (GitHub was still computing it) is.
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pull_reads.clear();
        fake.pulls[2]["mergeable"] = json!(true);
        // The base moves under #1, and GitHub leaves its `updated_at` alone.
        fake.pulls[0]["mergeable"] = json!(false);
    }
    world.engine.sync_pull_requests(None).await.unwrap();
    {
        let fake = world.fake.lock().unwrap();
        assert_eq!(fake.pull_reads.get(&1), None);
        assert_eq!(fake.pull_reads.get(&2), None);
        assert_eq!(fake.pull_reads.get(&3), Some(&1));
    }
    let after = conflicts(&world).await;
    assert_eq!(after[&1], MergeableState::Clean, "not asked again yet");
    assert_eq!(after[&3], MergeableState::Clean);

    // Another pull request merged since #1 was checked: its base moved, so
    // it is asked again although its own listing did not change.
    {
        let mut fake = world.fake.lock().unwrap();
        let mut merged = pull_json(4, "octo", "sha4");
        merged["state"] = json!("closed");
        merged["merged"] = json!(true);
        merged["merged_at"] = json!(Utc::now().to_rfc3339());
        merged["closed_at"] = json!(Utc::now().to_rfc3339());
        fake.pulls.push(merged);
    }
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(conflicts(&world).await[&1], MergeableState::Conflicting);
    let merged = world
        .engine
        .pull_requests(PullRequestFilter::Merged)
        .await
        .unwrap();
    assert_eq!(merged[0].mergeable, MergeableState::Unknown);
}

#[tokio::test]
async fn a_merge_from_hulahoop_has_the_other_pull_requests_checked_again() {
    let world = world().await;
    world.fake.lock().unwrap().pulls =
        vec![pull_json(1, "octo", "sha1"), pull_json(2, "octo", "sha2")];
    world.approve(2);
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(conflicts(&world).await[&1], MergeableState::Clean);

    // #2 merges from here. GitHub's merge time is older than #1's check,
    // so only the merge itself can tell the sync that #1's base moved.
    world.fake.lock().unwrap().pulls[0]["mergeable"] = json!(false);
    world
        .engine
        .merge_pull_request(world.repo, 2, MergeMethod::Squash, None)
        .await
        .unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(conflicts(&world).await[&1], MergeableState::Conflicting);

    // The detail reads the check live and says it before review and CI.
    let detail = world
        .engine
        .pull_request_detail(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.pull_request.mergeable, MergeableState::Conflicting);
    assert_eq!(
        detail.merge_blocked_reason.as_deref(),
        Some("This branch has conflicts with main; resolve them before merging")
    );

    // Resolved on GitHub: the live read clears it from the list too.
    world.fake.lock().unwrap().pulls[0]["mergeable"] = json!(true);
    world
        .engine
        .pull_request_detail(world.repo, 1)
        .await
        .unwrap();
    assert_eq!(conflicts(&world).await[&1], MergeableState::Clean);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn merge_and_review_buttons_say_why_they_are_off() {
    let world = world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls = vec![
            pull_json(1, "hulahoop-dev[bot]", "sha1"),
            pull_json(2, ME, "sha2"),
        ];
        fake.reviews.insert(
            1,
            vec![json!({ "user": { "login": "octo" }, "state": "APPROVED" })],
        );
        fake.checks.insert(
            "sha1".into(),
            vec![json!({ "name": "ci", "status": "completed", "conclusion": "failure" })],
        );
    }

    // No token: everything is off for the same reason, and reading uses
    // nothing, so the detail cannot be fetched either.
    assert!(world
        .engine
        .pull_request_detail(world.repo, 1)
        .await
        .is_err());

    world.engine.set_github_token(GOOD).await.unwrap();
    let detail = world
        .engine
        .pull_request_detail(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(detail.can_review);
    assert!(!detail.can_merge);
    assert_eq!(
        detail.merge_blocked_reason.as_deref(),
        Some("CI is failing")
    );
    assert_eq!(
        detail.merge_methods,
        vec![MergeMethod::Merge, MergeMethod::Squash]
    );
    assert_eq!(detail.files.len(), 1);
    assert_eq!(detail.comments.len(), 1);
    assert_eq!(detail.checks.len(), 1);

    let own = world
        .engine
        .pull_request_detail(world.repo, 2)
        .await
        .unwrap()
        .unwrap();
    assert!(!own.can_review);
    assert_eq!(own.review_blocked_reason.as_deref(), Some(OWN_PULL_REASON));
    assert!(
        own.can_merge,
        "your own pull request needs no approval: {:?}",
        own.merge_blocked_reason
    );

    // The pure gate, rule by rule.
    let mut pull = detail.pull_request.clone();
    assert_eq!(pull.mergeable, MergeableState::Clean);
    pull.ci_state = CiState::None;
    let methods = [MergeMethod::Squash];
    let open = gate(Some(ME), &pull, &methods, None);
    assert!(open.can_merge, "no checks at all counts as passing");
    let none = gate(None, &pull, &methods, None);
    assert_eq!(none.review_blocked_reason.as_deref(), Some(NO_TOKEN_REASON));
    assert_eq!(none.merge_blocked_reason.as_deref(), Some(NO_TOKEN_REASON));
    pull.draft = true;
    assert_eq!(
        gate(Some(ME), &pull, &methods, None)
            .merge_blocked_reason
            .as_deref(),
        Some("This pull request is still a draft")
    );
    pull.draft = false;
    pull.review_state = ReviewState::ChangesRequested;
    assert!(!gate(Some(ME), &pull, &methods, None).can_merge);
    pull.review_state = ReviewState::Approved;
    pull.ci_state = CiState::Running;
    assert_eq!(
        gate(Some(ME), &pull, &methods, None)
            .merge_blocked_reason
            .as_deref(),
        Some("CI is still running")
    );
    pull.ci_state = CiState::Passing;
    pull.mergeable = MergeableState::Unknown;
    assert!(
        gate(Some(ME), &pull, &methods, None).can_merge,
        "a check GitHub is still computing does not hold the merge back"
    );
    assert!(!gate(Some(ME), &pull, &[], None).can_merge);

    // A conflict is said before waiting on a review or on CI: no approval
    // and no green build make it mergeable.
    pull.mergeable = MergeableState::Conflicting;
    pull.review_state = ReviewState::ReviewRequested;
    pull.ci_state = CiState::Failing;
    let conflicting = gate(Some(ME), &pull, &methods, None);
    assert!(!conflicting.can_merge);
    assert_eq!(
        conflicting.merge_blocked_reason.as_deref(),
        Some("This branch has conflicts with main; resolve them before merging")
    );
    assert!(conflicting.can_review, "a conflict does not stop a review");
    pull.draft = true;
    assert_eq!(
        gate(Some(ME), &pull, &methods, None)
            .merge_blocked_reason
            .as_deref(),
        Some("This pull request is still a draft")
    );
    pull.draft = false;

    pull.merged = true;
    assert_eq!(
        gate(Some(ME), &pull, &methods, None)
            .review_blocked_reason
            .as_deref(),
        Some("This pull request is already merged")
    );
}

#[tokio::test]
async fn comments_without_a_token_stay_in_hulahoop() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1")];
    let comment = world
        .engine
        .add_pull_request_comment(world.repo, 1, "src/lib.rs", 2, DiffSide::Right, "why?")
        .await
        .unwrap();
    assert!(comment.pending && comment.only_in_hulahoop);
    assert_eq!(comment.author_login, "you");
    let refused = world
        .engine
        .review_pull_request(world.repo, 1, ReviewEvent::Approve, Some("ok"))
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), NO_TOKEN_REASON);
    assert!(world
        .engine
        .delete_pull_request_comment(&comment.id)
        .await
        .unwrap());
    assert!(world
        .engine
        .delete_pull_request_comment("github-7")
        .await
        .is_err());
}

#[tokio::test]
async fn requesting_changes_sends_the_comments_and_reopens_the_task() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1")];
    let issue = world.task("in_review", 1).await;
    world.engine.set_github_token(GOOD).await.unwrap();
    world
        .engine
        .add_pull_request_comment(
            world.repo,
            1,
            "src/lib.rs",
            2,
            DiffSide::Right,
            "rename this",
        )
        .await
        .unwrap();

    // A comment on another pull request is not part of this review.
    world
        .engine
        .add_pull_request_comment(world.repo, 9, "a", 1, DiffSide::Left, "x")
        .await
        .unwrap();

    // GitHub refuses: the task stays in review and the comment stays pending.
    world.fake.lock().unwrap().refuse_reviews = true;
    let refused = world
        .engine
        .review_pull_request(
            world.repo,
            1,
            ReviewEvent::RequestChanges,
            Some("Please fix"),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Review cannot be submitted"), "{refused}");
    assert_eq!(world.status_of(issue).await, "in_review");
    let pending: i64 =
        sqlx::query_scalar("select count(*) from pull_request_comments where number = 1")
            .fetch_one(&world.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(pending, 1);

    world.fake.lock().unwrap().refuse_reviews = false;
    let detail = world
        .engine
        .review_pull_request(
            world.repo,
            1,
            ReviewEvent::RequestChanges,
            Some("Please fix"),
        )
        .await
        .unwrap();
    let posted = world.fake.lock().unwrap().posted_reviews.clone();
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0]["body"]["event"], "REQUEST_CHANGES");
    assert_eq!(posted[0]["body"]["body"], "Please fix");
    assert_eq!(
        posted[0]["body"]["comments"],
        json!([{ "path": "src/lib.rs", "line": 2, "side": "RIGHT", "body": "rename this" }])
    );
    assert!(detail.comments.iter().all(|c| !c.pending));
    assert_eq!(
        detail.pull_request.review_state,
        ReviewState::ChangesRequested
    );
    assert_eq!(world.status_of(issue).await, "in_progress");
    let note: String = sqlx::query_scalar(
            "select body from comments where issue_id = ? and author_type = 'human' order by created_at desc limit 1",
        )
        .bind(issue)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap();
    assert!(
        note.contains("Please fix") && note.contains("rename this"),
        "{note}"
    );

    // An empty change request is refused; an approval needs no note.
    let empty = world
        .engine
        .review_pull_request(world.repo, 1, ReviewEvent::RequestChanges, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        empty.contains("a note or at least one line comment"),
        "{empty}"
    );
    world
        .engine
        .review_pull_request(world.repo, 1, ReviewEvent::Approve, None)
        .await
        .unwrap();
}

/// Once merged, a branch left on GitHub can be deleted from the screen,
/// and the link goes away with it. A fork's branch is never offered.
#[tokio::test]
async fn a_merged_pull_request_offers_to_delete_its_branch() {
    let world = world().await;
    let mut fork = pull_json(2, "stranger", "sha2");
    fork["head"]["repo"] = json!({ "full_name": "stranger/widgets" });
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1"), fork];
        fake.branches = vec!["hul-1".into(), "hul-2".into()];
    }
    world.approve(1);
    world.approve(2);
    world.engine.set_github_token(GOOD).await.unwrap();

    let open = world
        .engine
        .pull_request_detail(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(
        !open.can_delete_branch,
        "an open pull request keeps its branch"
    );
    let refused = world
        .engine
        .delete_pull_request_branch(world.repo, 1)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("not merged"), "{refused}");

    for number in [1, 2] {
        world
            .engine
            .merge_pull_request(world.repo, number, MergeMethod::Squash, None)
            .await
            .unwrap();
    }
    let merged = world
        .engine
        .pull_request_detail(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(merged.can_delete_branch);
    let forked = world
        .engine
        .pull_request_detail(world.repo, 2)
        .await
        .unwrap()
        .unwrap();
    assert!(!forked.can_delete_branch, "a fork's branch is not ours");
    assert!(world
        .engine
        .delete_pull_request_branch(world.repo, 2)
        .await
        .is_err());

    let after = world
        .engine
        .delete_pull_request_branch(world.repo, 1)
        .await
        .unwrap();
    assert!(!after.can_delete_branch);
    assert_eq!(
        world.fake.lock().unwrap().branches,
        vec!["hul-2".to_string()]
    );
    // Deleting again, after GitHub already did, is not an error.
    world
        .engine
        .delete_pull_request_branch(world.repo, 1)
        .await
        .unwrap();
}

#[tokio::test]
async fn merging_a_linked_pull_request_closes_its_task() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1")];
    world.approve(1);
    let issue = world.task("in_review", 1).await;
    world.engine.set_github_token(GOOD).await.unwrap();

    let merged = world
        .engine
        .merge_pull_request(world.repo, 1, MergeMethod::Squash, Some("sha1"))
        .await
        .unwrap();
    assert!(merged.merged);
    assert_eq!(merged.review_state, ReviewState::Merged);
    let sent = world.fake.lock().unwrap().merges[0]["body"].clone();
    assert_eq!(sent["merge_method"], "squash");
    // The merge is pinned to the head the person saw.
    assert_eq!(sent["sha"], "sha1");

    let task = IssueService::new(&world.engine.db)
        .get(issue)
        .await
        .unwrap();
    assert_eq!(task.status, "done");
    assert_eq!(
        task.merge_revision.as_deref(),
        Some("feedfacecafe0123456789")
    );
    let base: Option<String> = sqlx::query_scalar("select base_revision from repos where id = ?")
        .bind(world.repo)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(base.as_deref(), Some("feedfacecafe0123456789"));
    let last: Option<String> =
        sqlx::query_scalar("select last_merge_method from pull_request_repos where repo_id = ?")
            .bind(world.repo)
            .fetch_one(&world.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(last.as_deref(), Some("squash"));
    assert_eq!(
        world
            .engine
            .pull_requests(PullRequestFilter::Merged)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn run_diff_streams_the_current_diff_then_changes_then_the_final_one() {
    let world = world().await;
    let issue = world.task("in_progress", 1).await;
    let run = world.run(issue, "running").await;

    world.engine.record_live_diff(run, "first\n").await.unwrap();

    let schema = schema_as_owner(world.engine.clone()).await;
    let mut stream = schema.execute_stream(format!(
        "subscription {{ runDiff(runId: \"{run}\") {{ runId patch sha live updatedAt }} }}"
    ));
    let next = |response: async_graphql::Response| {
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()["runDiff"].clone()
    };
    let current = next(stream.next().await.unwrap());
    assert_eq!(current["patch"], "first\n");
    assert_eq!(current["live"], true);

    // A repeat is not news; a change is.
    world.engine.record_live_diff(run, "first\n").await.unwrap();
    world
        .engine
        .record_live_diff(run, "second\n")
        .await
        .unwrap();
    let update = next(stream.next().await.unwrap());
    assert_eq!(update["patch"], "second\n");
    assert_eq!(update["sha"], db::sha256_hex(b"second\n"));

    let completion: RunCompletion =
        serde_json::from_value(json!({ "status": "failed", "diff": "final\n" })).unwrap();
    world.engine.complete_run(run, completion).await.unwrap();
    let last = next(stream.next().await.unwrap());
    assert_eq!(last["patch"], "final\n");
    assert_eq!(last["live"], false);
    assert!(
        stream.next().await.is_none(),
        "the stream ends after the final diff"
    );

    // A watcher arriving late gets the final diff and nothing more, and a
    // runner that reports after the end is ignored.
    world.engine.record_live_diff(run, "late\n").await.unwrap();
    let mut late = schema.execute_stream(format!(
        "subscription {{ runDiff(runId: \"{run}\") {{ patch live }} }}"
    ));
    let only = next(late.next().await.unwrap());
    assert_eq!(only["patch"], "final\n");
    assert_eq!(only["live"], false);
    assert!(late.next().await.is_none());
}

async fn merge_refusal(world: &World, method: MergeMethod, sha: Option<&str>) -> String {
    world
        .engine
        .merge_pull_request(world.repo, 1, method, sha)
        .await
        .unwrap_err()
        .to_string()
}

async fn set_status(world: &World, issue: Uuid, status: &str) {
    sqlx::query("update issues set status = ? where id = ?")
        .bind(status)
        .bind(issue)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

/// The desktop greys the button out, but the server decides: a merge the
/// gate refuses never reaches GitHub, whatever the caller sends.
#[tokio::test]
async fn the_server_refuses_a_merge_the_gate_does_not_allow() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1")];
    let issue = world.task("in_review", 1).await;
    world.engine.set_github_token(GOOD).await.unwrap();

    let refused = merge_refusal(&world, MergeMethod::Squash, None).await;
    assert_eq!(refused, "Waiting for an approving review");

    world.approve(1);
    let run = world.run(issue, "running").await;
    let refused = merge_refusal(&world, MergeMethod::Squash, None).await;
    assert_eq!(refused, "An agent is still working on WID-1");
    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(run)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();

    set_status(&world, issue, "in_progress").await;
    let refused = merge_refusal(&world, MergeMethod::Squash, None).await;
    assert_eq!(refused, "Move WID-1 to In review before merging");
    set_status(&world, issue, "in_review").await;

    // The repository does not allow rebase merges.
    let refused = merge_refusal(&world, MergeMethod::Rebase, None).await;
    assert!(
        refused.contains("does not allow rebase merges"),
        "{refused}"
    );

    // New commits since the person looked: refused before GitHub is asked.
    let refused = merge_refusal(&world, MergeMethod::Squash, Some("sha0")).await;
    assert!(
        refused.contains("New commits were pushed to #1"),
        "{refused}"
    );

    assert!(world.fake.lock().unwrap().merges.is_empty());
    assert_eq!(world.status_of(issue).await, "in_review");

    // A task that is already done does not stand in the way.
    set_status(&world, issue, "done").await;
    let merged = world
        .engine
        .merge_pull_request(world.repo, 1, MergeMethod::Merge, None)
        .await
        .unwrap();
    assert!(merged.merged);
    assert_eq!(world.fake.lock().unwrap().merges[0]["body"]["sha"], "sha1");
}

#[tokio::test]
async fn a_merge_github_refuses_leaves_the_task_alone() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1")];
    world.approve(1);
    let issue = world.task("in_review", 1).await;
    world.engine.set_github_token(GOOD).await.unwrap();
    world.fake.lock().unwrap().refuse_merges = true;

    let refused = merge_refusal(&world, MergeMethod::Squash, Some("sha1")).await;
    assert!(refused.contains("not mergeable"), "{refused}");
    let task = IssueService::new(&world.engine.db)
        .get(issue)
        .await
        .unwrap();
    assert_eq!(task.status, "in_review");
    assert_eq!(task.merge_revision, None);
    let cached = world
        .engine
        .load_pull(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(!cached.merged);
    let last: Option<String> =
        sqlx::query_scalar("select last_merge_method from pull_request_repos where repo_id = ?")
            .bind(world.repo)
            .fetch_optional(&world.engine.db.pool)
            .await
            .unwrap()
            .flatten();
    assert_eq!(last, None);
}

/// A sync that read GitHub before a merge finishes after it: what it read
/// is older than the merge and must not write the pull request back open.
#[tokio::test]
async fn a_sync_read_before_a_merge_does_not_reopen_it() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1")];
    world.approve(1);
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    let read_before = world.fake.lock().unwrap().pulls[0].clone();

    world
        .engine
        .merge_pull_request(world.repo, 1, MergeMethod::Squash, None)
        .await
        .unwrap();
    let repo = world.engine.linked_repo(world.repo).await.unwrap().unwrap();
    world
        .engine
        .store_pull(
            &repo,
            &read_before,
            ReviewState::Approved,
            AskedNow::default(),
            None,
        )
        .await
        .unwrap();
    let cached = world
        .engine
        .load_pull(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(
        cached.merged,
        "the stale read reopened the merged pull request"
    );
    assert_eq!(cached.review_state, ReviewState::Merged);

    // Even a read stamped the same second as the merge does not undo it.
    let mut same_second = read_before.clone();
    same_second["updated_at"] = json!(cached.updated_at.to_rfc3339());
    world
        .engine
        .store_pull(
            &repo,
            &same_second,
            ReviewState::Approved,
            AskedNow::default(),
            None,
        )
        .await
        .unwrap();
    assert!(
        world
            .engine
            .load_pull(world.repo, 1)
            .await
            .unwrap()
            .unwrap()
            .merged
    );
}

/// A pull request missing from the open listing is only dropped when GitHub
/// says it is gone, never because GitHub had a bad moment.
#[tokio::test]
async fn a_cached_pull_request_is_only_dropped_when_github_says_it_is_gone() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![
        pull_json(1, "hulahoop-dev[bot]", "sha1"),
        pull_json(2, "octo", "sha2"),
    ];
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    let open = |world: &World| {
        let engine = world.engine.clone();
        async move {
            engine
                .pull_requests(PullRequestFilter::Open)
                .await
                .unwrap()
                .len()
        }
    };
    assert_eq!(open(&world).await, 2);

    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls.retain(|p| p["number"] == 1);
        fake.broken = vec![2];
    }
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(
        open(&world).await,
        2,
        "a server error dropped a cached pull request"
    );

    world.fake.lock().unwrap().broken.clear();
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(open(&world).await, 1);
}

#[tokio::test]
async fn a_review_the_gate_does_not_allow_is_refused_before_github() {
    let world = world().await;
    world.fake.lock().unwrap().pulls = vec![pull_json(1, ME, "sha1")];
    world.engine.set_github_token(GOOD).await.unwrap();
    let refused = world
        .engine
        .review_pull_request(world.repo, 1, ReviewEvent::Approve, Some("ship it"))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(refused, OWN_PULL_REASON);
    assert!(world.fake.lock().unwrap().posted_reviews.is_empty());
}

/// Whichever way a run ends, a watcher gets the final diff and the stream
/// ends: no watcher is left waiting on a run that is over.
#[tokio::test]
async fn run_diff_ends_when_a_run_is_cancelled_or_reaped() {
    let world = world().await;
    let issue = world.task("in_progress", 1).await;
    let schema = schema_as_owner(world.engine.clone()).await;
    let watch = |run: Uuid| {
        schema.execute_stream(format!(
            "subscription {{ runDiff(runId: \"{run}\") {{ patch live }} }}"
        ))
    };
    let next = |response: async_graphql::Response| {
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()["runDiff"].clone()
    };
    async fn within<F: Future>(what: F) -> F::Output {
        time::timeout(Duration::from_secs(5), what)
            .await
            .expect("the watcher was left waiting")
    }

    let cancelled = world.run(issue, "running").await;
    world
        .engine
        .record_live_diff(cancelled, "working\n")
        .await
        .unwrap();
    let mut stream = watch(cancelled);
    assert_eq!(next(stream.next().await.unwrap())["live"], true);
    world.engine.cancel_run(cancelled).await.unwrap();
    let last = next(within(stream.next()).await.unwrap());
    assert_eq!(last["live"], false);
    assert_eq!(last["patch"], "working\n");
    assert!(within(stream.next()).await.is_none());

    let reaped = world.run(issue, "running").await;
    world
        .engine
        .record_live_diff(reaped, "dying\n")
        .await
        .unwrap();
    let mut stream = watch(reaped);
    assert_eq!(next(stream.next().await.unwrap())["live"], true);
    let dead = world.engine.reap_dead_runs().await.unwrap();
    assert!(dead.iter().any(|run| run.id == reaped));
    let last = next(within(stream.next()).await.unwrap());
    assert_eq!(last["live"], false);
    assert!(within(stream.next()).await.is_none());
}

/// A watcher that falls behind the other runs' signals still sees its own
/// run's change: falling behind means "look again", never "skip".
#[tokio::test]
async fn a_watcher_that_falls_behind_reads_the_diff_again() {
    let world = world().await;
    let issue = world.task("in_progress", 1).await;
    let run = world.run(issue, "running").await;
    world.engine.record_live_diff(run, "first\n").await.unwrap();
    let schema = schema_as_owner(world.engine.clone()).await;
    let mut stream = schema.execute_stream(format!(
        "subscription {{ runDiff(runId: \"{run}\") {{ patch live }} }}"
    ));
    let first = stream.next().await.unwrap().data.into_json().unwrap();
    assert_eq!(first["runDiff"]["patch"], "first\n");

    // This run's signal is pushed out of the channel by everyone else's.
    world
        .engine
        .record_live_diff(run, "second\n")
        .await
        .unwrap();
    for _ in 0..1000 {
        world.engine.publish_diff(Uuid::now_v7());
    }
    let update = time::timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("the change was lost")
        .unwrap()
        .data
        .into_json()
        .unwrap();
    assert_eq!(update["runDiff"]["patch"], "second\n");
    assert_eq!(update["runDiff"]["live"], true);
}

fn review_by(login: &str, state: &str, commit: &str) -> Value {
    json!({ "user": { "login": login, "type": "User" }, "state": state, "commit_id": commit })
}

/// A request for changes holds until the author pushes; then the pull
/// request waits on its reviewer again, one round further on.
#[test]
fn a_push_after_a_change_request_starts_the_next_round() {
    let pull = pull_json(1, "hulahoop-dev[bot]", "sha2");
    let waiting = review(&pull, &[review_by(ME, "CHANGES_REQUESTED", "sha2")]);
    assert_eq!(waiting.state, ReviewState::ChangesRequested);
    assert_eq!(waiting.changes_requested, Some(1));

    let answered = review(&pull, &[review_by(ME, "CHANGES_REQUESTED", "sha1")]);
    assert_eq!(answered.state, ReviewState::ReviewRequested);
    assert_eq!(answered.changes_requested, Some(1));

    let twice = [
        review_by(ME, "CHANGES_REQUESTED", "sha0"),
        review_by("octo", "APPROVED", "sha1"),
        review_by(ME, "CHANGES_REQUESTED", "sha1"),
    ];
    let third = review(&pull, &twice);
    assert_eq!(third.state, ReviewState::ReviewRequested);
    assert_eq!(third.changes_requested, Some(2));

    let mut withdrawn = review_by(ME, "DISMISSED", "sha1");
    withdrawn["user"]["login"] = json!("octo");
    let dismissed = review(&pull, &[withdrawn, review_by(ME, "APPROVED", "sha2")]);
    assert_eq!(dismissed.state, ReviewState::Approved);
    assert_eq!(dismissed.changes_requested, Some(0));

    assert_eq!(
        reviewers_to_ask_again(&pull, &twice),
        vec![ME.to_string()],
        "only the requests the push answered are asked again"
    );
    assert!(
        reviewers_to_ask_again(&pull, &[review_by(ME, "CHANGES_REQUESTED", "sha2")]).is_empty()
    );
}

/// An agent's rework lists the pull request under "Needs my review" again,
/// with its round, and GitHub is asked to put the reviewer back on it.
#[tokio::test]
async fn a_reworked_pull_request_needs_review_again() {
    let world = world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha2")];
        fake.reviews
            .insert(1, vec![review_by(ME, "CHANGES_REQUESTED", "sha1")]);
    }
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();

    let waiting = world
        .engine
        .pull_requests(PullRequestFilter::NeedsMyReview)
        .await
        .unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].review_state, ReviewState::ReviewRequested);
    assert_eq!(waiting[0].changes_requested, 1);

    world
        .engine
        .ask_for_review_again(world.repo, 1)
        .await
        .unwrap();
    assert_eq!(
        world.fake.lock().unwrap().asked_again,
        vec![(1, json!([ME]))]
    );
}

#[test]
fn token_hints_show_the_kind_and_the_last_four() {
    assert_eq!(
        token_hint("github_pat_11ABCDEFG0123a1B2"),
        "github_pat_…a1B2"
    );
    assert_eq!(token_hint("ghp_abcdefghijklmnop"), "ghp_…mnop");
    assert_eq!(token_hint("short"), "…");
}

fn thread(resolved: bool, outdated: bool, comments: Vec<Value>) -> Value {
    json!({ "isResolved": resolved, "isOutdated": outdated,
                "comments": { "nodes": comments } })
}

fn thread_comment(author: &str, path: &str, line: Option<i64>, body: &str) -> Value {
    json!({ "author": { "login": author }, "body": body, "path": path,
                "line": line, "originalLine": 9,
                "url": "https://github.com/acme/widgets/pull/1#discussion_r1" })
}

/// A world with pull request 1 at `sha1`, a token, and nothing else wrong.
async fn feedback_world() -> World {
    let world = world().await;
    world.engine.set_github_token(GOOD).await.unwrap();
    let mut fake = world.fake.lock().unwrap();
    fake.pulls = vec![pull_json(1, "hulahoop-dev[bot]", "sha1")];
    fake.rest_comments = Some(vec![]);
    drop(fake);
    world
}

#[tokio::test]
async fn a_failing_check_reaches_the_input_with_its_summary_and_annotations() {
    let world = feedback_world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.checks.insert(
                "sha1".into(),
                vec![
                    json!({ "id": 11, "name": "fmt", "status": "completed", "conclusion": "success" }),
                    json!({ "id": 12, "name": "neutral", "status": "completed", "conclusion": "neutral" }),
                    json!({ "id": 13, "name": "skip", "status": "completed", "conclusion": "skipped" }),
                    json!({ "id": 14, "name": "slow", "status": "in_progress", "conclusion": null }),
                    json!({ "id": 15, "name": "CodeQL", "status": "completed", "conclusion": "failure",
                            "html_url": "https://github.com/acme/widgets/runs/15",
                            "output": { "title": "2 new alerts", "summary": "Found a SQL injection",
                                        "annotations_count": 1 } }),
                ],
            );
        fake.annotations.insert(
                15,
                vec![json!({ "path": "src/db.rs", "start_line": 12, "annotation_level": "failure",
                             "title": "rust/sql-injection", "message": "User input reaches a query" })],
            );
        fake.statuses.insert(
                "sha1".into(),
                json!({ "state": "failure", "statuses": [
                    { "context": "deploy", "state": "error", "description": "deploy broke",
                      "target_url": "https://ci/deploy" },
                    { "context": "lint", "state": "success", "description": "ok", "target_url": null },
                ] }),
            );
    }
    let input = world
        .engine
        .pull_request_feedback(world.repo, 1)
        .await
        .unwrap()
        .expect("a failing check is a section");
    assert_eq!(input.number, 1);
    assert_eq!(input.url, "https://github.com/acme/widgets/pull/1");
    assert_eq!(input.head_sha, "sha1");
    let names: Vec<&str> = input.checks.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["CodeQL", "deploy"], "only what is not passing");
    let codeql = &input.checks[0];
    assert_eq!(codeql.conclusion, "failure");
    assert_eq!(
        codeql.url.as_deref(),
        Some("https://github.com/acme/widgets/runs/15")
    );
    assert_eq!(codeql.title.as_deref(), Some("2 new alerts"));
    assert_eq!(codeql.summary.as_deref(), Some("Found a SQL injection"));
    assert_eq!(codeql.annotations.len(), 1);
    let note = &codeql.annotations[0];
    assert_eq!((note.path.as_str(), note.start_line), ("src/db.rs", 12));
    assert_eq!(note.title.as_deref(), Some("rust/sql-injection"));
    assert_eq!(note.message, "User input reaches a query");
    let deploy = &input.checks[1];
    assert_eq!(deploy.conclusion, "error");
    assert_eq!(deploy.summary.as_deref(), Some("deploy broke"));
    assert_eq!(deploy.url.as_deref(), Some("https://ci/deploy"));
}

#[tokio::test]
async fn an_unresolved_bot_comment_arrives_with_path_and_line_and_a_resolved_one_does_not() {
    let world = feedback_world().await;
    world.fake.lock().unwrap().threads = vec![
        thread(
            false,
            false,
            vec![thread_comment(
                "github-advanced-security[bot]",
                "src/db.rs",
                Some(12),
                "Query built from user input",
            )],
        ),
        thread(
            true,
            false,
            vec![thread_comment(
                "octo",
                "src/old.rs",
                Some(1),
                "fixed already",
            )],
        ),
        thread(
            false,
            true,
            vec![thread_comment("octo", "src/moved.rs", None, "still open")],
        ),
    ];
    let input = world
        .engine
        .pull_request_feedback(world.repo, 1)
        .await
        .unwrap()
        .expect("an unresolved comment is a section");
    assert!(input.checks.is_empty());
    let bodies: Vec<&str> = input.comments.iter().map(|c| c.body.as_str()).collect();
    assert!(
        bodies.contains(&"Query built from user input"),
        "{bodies:?}"
    );
    assert!(!bodies.contains(&"fixed already"), "{bodies:?}");
    let bot = input
        .comments
        .iter()
        .find(|c| c.body.starts_with("Query"))
        .unwrap();
    assert_eq!(bot.author, "github-advanced-security[bot]");
    assert_eq!((bot.path.as_str(), bot.line), ("src/db.rs", 12));
    // An outdated thread is still unresolved; it keeps its original line.
    let outdated = input
        .comments
        .iter()
        .find(|c| c.body == "still open")
        .unwrap();
    assert_eq!((outdated.path.as_str(), outdated.line), ("src/moved.rs", 9));
}

#[tokio::test]
async fn nothing_failing_and_nothing_unresolved_is_no_section() {
    let world = feedback_world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.checks.insert(
            "sha1".into(),
            vec![
                json!({ "id": 1, "name": "ci", "status": "completed", "conclusion": "success" }),
                json!({ "id": 2, "name": "n", "status": "completed", "conclusion": "neutral" }),
                json!({ "id": 3, "name": "s", "status": "completed", "conclusion": "skipped" }),
            ],
        );
        fake.statuses.insert(
                "sha1".into(),
                json!({ "state": "success", "statuses": [
                    { "context": "lint", "state": "success", "description": "ok", "target_url": null } ] }),
            );
        fake.threads = vec![thread(
            true,
            false,
            vec![thread_comment("octo", "src/a.rs", Some(1), "done")],
        )];
    }
    assert!(world
        .engine
        .pull_request_feedback(world.repo, 1)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_broken_graphql_falls_back_to_the_rest_comments_that_still_point_at_a_line() {
    let world = feedback_world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.graphql_broken = true;
        fake.rest_comments = Some(vec![
            json!({ "id": 1, "path": "src/a.rs", "line": 3, "body": "keep me",
                        "user": { "login": "octo" }, "created_at": "2026-01-01T00:00:00Z" }),
            json!({ "id": 2, "path": "src/b.rs", "line": null, "body": "outdated",
                        "user": { "login": "octo" }, "created_at": "2026-01-01T00:00:00Z" }),
        ]);
    }
    let input = world
        .engine
        .pull_request_feedback(world.repo, 1)
        .await
        .unwrap()
        .expect("the fallback still yields comments");
    let bodies: Vec<&str> = input.comments.iter().map(|c| c.body.as_str()).collect();
    assert_eq!(bodies, vec!["keep me"]);
    assert_eq!(input.comments[0].line, 3);
}

/// The caller swallows this error, so a GitHub outage never fails a claim.
#[tokio::test]
async fn a_pull_request_that_cannot_be_read_is_an_error_not_a_panic() {
    let world = world().await;
    assert!(world
        .engine
        .pull_request_feedback(world.repo, 1)
        .await
        .is_err());
}
