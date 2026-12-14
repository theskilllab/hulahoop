//! What the app is told about a repository whose base has no files: the
//! base it is created with, whether it is empty, its GitHub name, why its
//! last fetch failed, and whether GitHub says it has no commits.

use super::build_schema;
use super::repo_less::as_owner;
use crate::db::Db;
use crate::engine::Engine;
use crate::services::RunnerJobService;
use axum::extract::Path as UrlPath;
use axum::http::{HeaderMap, StatusCode};
use axum::routing;
use chrono::Utc;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const KEY: &str = include_str!("../../../tests/fixtures/github_app_key.pem");

/// An engine with one project `App` and no repository.
pub(super) struct World {
    pub(super) engine: Arc<Engine>,
    pub(super) project: Uuid,
    owner: Uuid,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub(super) async fn world(engine_api: Option<String>) -> World {
    let directory = env::temp_dir().join(format!("hulahoop-gql-empty-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let project = Uuid::now_v7();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'App',?)")
        .bind(project)
        .bind(workspace)
        .bind(Utc::now())
        .execute(&db.pool)
        .await
        .unwrap();
    let mut engine = Engine::new(db);
    if let Some(api) = engine_api {
        engine.github_api = api;
        engine.set_github_app("123", KEY).await.unwrap();
    }
    let owner = engine.db.local_user_id().await.unwrap();
    World {
        engine: Arc::new(engine),
        project,
        owner,
        directory,
    }
}

impl World {
    pub(super) async fn gql(&self, query: String) -> Result<Value, String> {
        let response = build_schema(self.engine.clone())
            .execute(as_owner(self.owner, query))
            .await;
        match response.errors.first() {
            Some(error) => Err(error.message.clone()),
            None => Ok(response.data.into_json().unwrap()),
        }
    }

    /// Links a repository through `addRepo` and returns its id.
    pub(super) async fn link(&self, name: &str, url: &str, base: Option<&str>) -> Uuid {
        let project = self.project;
        let base = base
            .map(|base| format!(r#", baseBookmark: "{base}""#))
            .unwrap_or_default();
        let data = self
            .gql(format!(
                r#"mutation {{ addRepo(projectId: "{project}", name: "{name}", remoteUrl: "{url}"{base}) {{ id baseBookmark }} }}"#
            ))
            .await
            .unwrap_or_else(|error| panic!("addRepo was refused: {error}"));
        data["addRepo"]["id"].as_str().unwrap().parse().unwrap()
    }

    /// The repository as the app reads it.
    async fn read(&self, repo: Uuid) -> Value {
        let project = self.project;
        let data = self
            .gql(format!(
                r#"{{ repos(projectId: "{project}") {{ id name baseBookmark baseEmpty fullName fetchProblem }} }}"#
            ))
            .await
            .unwrap_or_else(|error| panic!("repos was refused: {error}"));
        data["repos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == json!(repo))
            .cloned()
            .expect("the repository is listed")
    }

    /// The runner finishes the repository's queued fetch with `result`, or
    /// with `error`.
    pub(super) async fn finish_fetch(&self, repo: Uuid, result: Value, error: Option<&str>) {
        let job: Uuid = sqlx::query_scalar(
            "select id from runner_jobs where repo_id = ? and kind = 'fetch' and status = 'queued' order by created_at limit 1",
        )
        .bind(repo)
        .fetch_one(&self.engine.db.pool)
        .await
        .unwrap();
        sqlx::query("update runner_jobs set status = 'running' where id = ?")
            .bind(job)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        self.engine
            .complete_job(job, result, error.map(str::to_string))
            .await
            .unwrap();
    }

    async fn queue_fetch(&self, repo: Uuid) {
        RunnerJobService::new(&self.engine.db)
            .queue(repo, None, "fetch", json!({}))
            .await
            .unwrap();
    }
}

/// The base is set when the repository is created, so the fetch queued with
/// it cannot create the wrong branch; without one it is `main`.
#[tokio::test]
async fn add_repo_creates_the_repository_with_its_base() {
    let w = world(None).await;
    let trunk = w.link("web", "/srv/web", Some("trunk")).await;
    let stored: String = sqlx::query_scalar("select base_bookmark from repos where id = ?")
        .bind(trunk)
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(stored, "trunk");
    let fetches: i64 =
        sqlx::query_scalar("select count(*) from runner_jobs where repo_id = ? and kind = 'fetch'")
            .bind(trunk)
            .fetch_one(&w.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(fetches, 1, "the fetch is queued with the repository");

    let main = w.link("api", "/srv/api", None).await;
    assert_eq!(w.read(main).await["baseBookmark"], "main");
}

/// `fullName` is `owner/name` for a GitHub repository and null otherwise.
#[tokio::test]
async fn a_github_repository_has_its_full_name() {
    let w = world(None).await;
    let github = w
        .link(
            "hulahoop-web",
            "https://github.com/theskilllab/hulahoop-web.git",
            None,
        )
        .await;
    let local = w.link("api", "/srv/api", None).await;
    assert_eq!(w.read(github).await["fullName"], "theskilllab/hulahoop-web");
    assert!(w.read(local).await["fullName"].is_null());
}

/// `baseEmpty` follows what the fetches report, and a new url forgets it.
#[tokio::test]
async fn base_empty_follows_the_fetches_and_a_new_url_resets_it() {
    let w = world(None).await;
    let repo = w.link("web", "/srv/web", None).await;
    assert_eq!(
        w.read(repo).await["baseEmpty"],
        false,
        "nothing fetched yet"
    );
    w.finish_fetch(
        repo,
        json!({"base_revision": "e0", "compared_with": "", "readme_line": null, "empty": true}),
        None,
    )
    .await;
    assert_eq!(w.read(repo).await["baseEmpty"], true);

    w.gql(format!(
        r#"mutation {{ updateRepo(id: "{repo}", remoteUrl: "/srv/elsewhere") {{ id }} }}"#
    ))
    .await
    .unwrap();
    assert_eq!(
        w.read(repo).await["baseEmpty"],
        false,
        "a new url forgets it"
    );
}

/// Done when "a push that is refused leaves the link in place and shows the
/// reason": the newest finished fetch's error is the repository's
/// `fetchProblem`, and a later fetch that succeeds clears it.
#[tokio::test]
async fn the_newest_failed_fetch_is_the_repositorys_problem() {
    let w = world(None).await;
    let repo = w.link("web", "/srv/web", None).await;
    assert!(w.read(repo).await["fetchProblem"].is_null());
    let reason = "This repository is empty and `main` could not be created: refusing to update checked out branch";
    w.finish_fetch(repo, Value::Null, Some(reason)).await;
    let read = w.read(repo).await;
    assert_eq!(read["fetchProblem"], reason, "{read}");
    assert_eq!(read["name"], "web", "the link stays");

    w.queue_fetch(repo).await;
    w.finish_fetch(
        repo,
        json!({"base_revision": "e0", "compared_with": "", "readme_line": null, "empty": true}),
        None,
    )
    .await;
    assert!(w.read(repo).await["fetchProblem"].is_null());
}

/// A fake GitHub with an installation for every repository. `acme/empty`
/// has no commits (409), `acme/full` has one, anything else is not found.
/// Only the installation token is accepted.
async fn fake_github() -> String {
    let app = axum::Router::new()
        .route(
            "/repos/{owner}/{repo}/installation",
            routing::get(|| async { axum::Json(json!({ "id": 77 })) }),
        )
        .route(
            "/app/installations/{id}/access_tokens",
            routing::post(|| async {
                (
                    StatusCode::CREATED,
                    axum::Json(json!({ "token": "ghs_installation" })),
                )
            }),
        )
        .route(
            "/repos/{owner}/{repo}/commits",
            routing::get(
                |UrlPath((owner, repo)): UrlPath<(String, String)>, headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    if !auth.ends_with("ghs_installation") {
                        return (
                            StatusCode::UNAUTHORIZED,
                            axum::Json(json!({"message": "Bad credentials"})),
                        );
                    }
                    match (owner.as_str(), repo.as_str()) {
                        ("acme", "empty") => (
                            StatusCode::CONFLICT,
                            axum::Json(json!({"message": "Git Repository is empty."})),
                        ),
                        ("acme", "full") => (StatusCode::OK, axum::Json(json!([{ "sha": "abc" }]))),
                        _ => (
                            StatusCode::NOT_FOUND,
                            axum::Json(json!({"message": "Not Found"})),
                        ),
                    }
                },
            ),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

/// Done when "the link dialog shows the line … for an empty repository, and
/// not for one with commits": the dialog's question to GitHub.
#[tokio::test]
async fn github_repo_empty_asks_github_whether_there_are_commits() {
    let w = world(Some(fake_github().await)).await;
    let empty = w
        .gql(r#"{ githubRepoEmpty(fullName: "acme/empty") }"#.to_string())
        .await
        .unwrap_or_else(|error| panic!("refused: {error}"));
    assert_eq!(empty["githubRepoEmpty"], true);
    let full = w
        .gql(r#"{ githubRepoEmpty(fullName: "acme/full") }"#.to_string())
        .await
        .unwrap_or_else(|error| panic!("refused: {error}"));
    assert_eq!(full["githubRepoEmpty"], false);
    w.gql(r#"{ githubRepoEmpty(fullName: "acme/missing") }"#.to_string())
        .await
        .expect_err("a repository GitHub does not find is an error, not an answer");
}
