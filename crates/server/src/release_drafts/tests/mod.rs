//! Release drafts against a fake GitHub on localhost that answers only the
//! commit a reference means, and records every request it is sent, so a test
//! can show that drafting writes nothing to GitHub.
//!
//! The world: project `Bali` with repositories `app` (acme/app), `web`
//! (acme/web) and `local` (no GitHub remote); `app`'s base line `c1..c8` is
//! recorded with the tags `v0.1.0` at c3 and `nightly` at c5; finished tasks
//! `Old work` (c2), `Add search` (#11, c4) and `Fix login` (no pull request,
//! c6). GitHub's `main` is at c8. No GitHub App is stored until a test calls
//! `connect_app`, and GitHub reports no checks on any commit. GitHub holds
//! no tag and no release page until a test publishes or puts one there.

use crate::auth::CurrentUser;
use crate::connectors::KIND_GITHUB_APP;
use crate::db::{now_rfc3339, Db};
use crate::engine::Engine;
use crate::github::PROVIDER;
use crate::gql::build_schema;
use crate::services::releases::{RecordedTag, ReleaseHistoryService};
use crate::services::{ConnectorService, MilestoneService};
use async_graphql::{Request, Variables};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde_json::{json, Value};
use sqlx::AssertSqlSafe;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

mod access;
mod ci;
mod github_writes;
mod notes;
mod publish;
mod publish_retry;
mod save;

pub(crate) use github_writes::OnPost;

pub(crate) const TOKEN: &str = "github_pat_releasedrafts1234";

const APP_KEY: &str = include_str!("../../../tests/fixtures/github_app_key.pem");

/// Every field of a `Release`, as the app asks for it.
pub(crate) const FIELDS: &str = "id milestoneId repo { id name } version name target targetCommit notes notesEdited prerelease status tasks { issue { id key title } prNumber leftOut } tasksProblem publishError publishUnanswered publishedAt githubUrl createdAt updatedAt";

/// The commit at `position` on the test line.
pub(crate) fn commit(position: i64) -> String {
    format!("{position:07x}{}", "b".repeat(33))
}

#[derive(Default)]
pub(crate) struct Fake {
    /// Branch name to the commit GitHub says it is at.
    pub(crate) branches: HashMap<String, String>,
    /// Commits GitHub knows besides the branches.
    pub(crate) commits: Vec<String>,
    /// References GitHub answers 422 for.
    pub(crate) unprocessable: Vec<String>,
    /// GitHub answers every commit read with a server error.
    pub(crate) down: bool,
    /// The check runs GitHub reports on any commit.
    pub(crate) check_runs: Vec<Value>,
    /// The combined commit status GitHub reports on any commit; null answers
    /// `pending` with no statuses, as GitHub does for a commit nobody reported on.
    pub(crate) combined: Value,
    /// GitHub answers the check runs and the commit status with a server error.
    pub(crate) checks_down: bool,
    /// The App installation's `permissions` on any repository; `None` is
    /// GitHub's 404, the App not installed there.
    pub(crate) installation: Option<Value>,
    /// GitHub answers the installation read with a server error.
    pub(crate) installation_down: bool,
    /// Every request: method and path.
    pub(crate) seen: Vec<(String, String)>,
    /// Tag name to the commit it points at.
    pub(crate) tags: HashMap<String, String>,
    /// Tag name to its release page: `id`, `html_url` and `tag_name`.
    pub(crate) pages: HashMap<String, Value>,
    /// The body of every installation token request.
    pub(crate) token_requests: Vec<Value>,
    /// The body of every `POST …/releases`.
    pub(crate) posts: Vec<Value>,
    /// What GitHub does with a `POST …/releases`.
    pub(crate) on_post: OnPost,
}

type Shared = Arc<Mutex<Fake>>;

async fn answer(State(fake): State<Shared>, method: Method, uri: Uri, body: Bytes) -> Response {
    let path = uri.path().to_string();
    let mut fake = fake.lock().unwrap();
    fake.seen.push((method.to_string(), path.clone()));
    let parts: Vec<&str> = path.trim_start_matches('/').splitn(5, '/').collect();
    if method != Method::GET {
        return github_writes::post(&mut fake, &parts, &body);
    }
    match parts.as_slice() {
        ["repos", _, _, "git", rest] if rest.starts_with("ref/tags/") => {
            github_writes::tag_ref(&fake, &rest["ref/tags/".len()..])
        }
        ["repos", _, _, "releases", rest] if rest.starts_with("tags/") => {
            github_writes::page(&fake, &rest["tags/".len()..])
        }
        _ => read(&fake, &parts).into_response(),
    }
}

fn read(fake: &Fake, parts: &[&str]) -> (StatusCode, Json<Value>) {
    match parts {
        ["user"] => (
            StatusCode::OK,
            Json(json!({ "login": "rez", "name": "Rez" })),
        ),
        ["repos", _, _] => (
            StatusCode::OK,
            Json(json!({ "permissions": { "push": true } })),
        ),
        ["repos", _, _, "pulls"] => (StatusCode::OK, Json(json!([]))),
        ["repos", _, _, "installation"] => installation(fake),
        ["repos", _, _, "commits", reference] if reference.contains('/') => checks(fake, reference),
        ["repos", _, _, "commits", reference] => {
            if fake.down {
                return (StatusCode::BAD_GATEWAY, Json(json!({ "message": "down" })));
            }
            if fake.unprocessable.iter().any(|r| r == reference) {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "message": "No commit found" })),
                );
            }
            let sha = fake.branches.get(*reference).cloned().or_else(|| {
                fake.commits
                    .iter()
                    .find(|c| c.as_str() == *reference)
                    .cloned()
            });
            match sha {
                Some(sha) => (StatusCode::OK, Json(json!({ "sha": sha }))),
                None => (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "message": "Not Found" })),
                ),
            }
        }
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Not Found" })),
        ),
    }
}

fn installation(fake: &Fake) -> (StatusCode, Json<Value>) {
    if fake.installation_down {
        return (StatusCode::BAD_GATEWAY, Json(json!({ "message": "down" })));
    }
    match &fake.installation {
        Some(permissions) => (
            StatusCode::OK,
            Json(json!({ "id": 77, "permissions": permissions })),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Not Found" })),
        ),
    }
}

/// `{sha}/check-runs` and `{sha}/status`, which the five-part split leaves
/// in the place of a reference.
fn checks(fake: &Fake, reference: &str) -> (StatusCode, Json<Value>) {
    if fake.checks_down {
        return (StatusCode::BAD_GATEWAY, Json(json!({ "message": "down" })));
    }
    match reference.rsplit_once('/').map(|(_, what)| what) {
        Some("check-runs") => (
            StatusCode::OK,
            Json(json!({ "total_count": fake.check_runs.len(), "check_runs": fake.check_runs })),
        ),
        Some("status") if fake.combined.is_null() => (
            StatusCode::OK,
            Json(json!({ "state": "pending", "statuses": [] })),
        ),
        Some("status") => (StatusCode::OK, Json(fake.combined.clone())),
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Not Found" })),
        ),
    }
}

async fn fake_github(fake: Shared) -> String {
    let app = Router::new().fallback(answer).with_state(fake);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

pub(crate) struct World {
    pub(crate) engine: Arc<Engine>,
    pub(crate) fake: Shared,
    pub(crate) user: Uuid,
    pub(crate) workspace: Uuid,
    pub(crate) project: Uuid,
    pub(crate) app: Uuid,
    pub(crate) web: Uuid,
    pub(crate) local: Uuid,
    pub(crate) milestone: Uuid,
    /// A milestone of another project of the workspace.
    pub(crate) foreign_milestone: Uuid,
    /// A milestone of no project.
    pub(crate) loose_milestone: Uuid,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn project(db: &Db, workspace: Uuid, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,?,?)")
        .bind(id)
        .bind(workspace)
        .bind(name)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn repo(db: &Db, project: Uuid, name: &str, remote: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,?,?,'1',?)")
        .bind(id).bind(project).bind(name).bind(remote).bind(now_rfc3339())
        .execute(&db.pool).await.unwrap();
    id
}

async fn milestone(db: &Db, workspace: Uuid, project: Option<Uuid>, title: &str) -> Uuid {
    MilestoneService::new(db)
        .create(workspace, project, title.into(), String::new(), None)
        .await
        .unwrap()
        .id
}

/// The world described at the top of this file, with a GitHub token given.
pub(crate) async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-release-drafts-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let bali = project(&db, workspace, "Bali").await;
    let other = project(&db, workspace, "Other").await;
    let app = repo(&db, bali, "app", "https://github.com/acme/app.git").await;
    let web = repo(&db, bali, "web", "git@github.com:acme/web.git").await;
    let local = repo(&db, bali, "local", "/srv/local").await;
    let tags = [("v0.1.0", 3), ("nightly", 5)].map(|(name, at)| RecordedTag {
        name: name.into(),
        revision: commit(at),
        tagged_at: None,
    });
    let line: Vec<String> = (1..=8).map(commit).collect();
    let history = ReleaseHistoryService::new(&db);
    history.record(app, 1, &line, &tags).await.unwrap();
    history.record(web, 1, &line, &[]).await.unwrap();
    let fake: Shared = Arc::default();
    {
        let mut fake = fake.lock().unwrap();
        fake.branches.insert("main".into(), commit(8));
        fake.commits = (1..=9).map(commit).collect();
    }
    let mut engine = Engine::new(db);
    engine.github_api = fake_github(fake.clone()).await;
    engine.set_github_token(TOKEN).await.unwrap();
    let user = engine.db.local_user_id().await.unwrap();
    let world = World {
        milestone: milestone(&engine.db, workspace, Some(bali), "Spring release").await,
        foreign_milestone: milestone(&engine.db, workspace, Some(other), "Other release").await,
        loose_milestone: milestone(&engine.db, workspace, None, "Loose release").await,
        engine: Arc::new(engine),
        fake,
        user,
        workspace,
        project: bali,
        app,
        web,
        local,
        directory,
    };
    world.task(1, "Old work", 2, None).await;
    world.task(2, "Add search", 4, Some(11)).await;
    world.task(3, "Fix login", 6, None).await;
    world
}

impl World {
    /// A Done task `BAL-{number}` of `app`, merged at line position `at`.
    pub(crate) async fn task(&self, number: i64, title: &str, at: i64, pr: Option<i64>) -> Uuid {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        sqlx::query(
            "insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, merge_revision, pr_number, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, 'done', ?, ?, ?, ?)",
        )
        .bind(id).bind(self.workspace).bind(self.project).bind(self.app)
        .bind(format!("BAL-{number}")).bind(number).bind(title)
        .bind(commit(at)).bind(pr).bind(&now).bind(&now)
        .execute(&self.engine.db.pool).await.unwrap();
        id
    }

    /// The id of the task with `key`.
    pub(crate) async fn task_id(&self, key: &str) -> Uuid {
        sqlx::query_scalar("select id from issues where issue_key = ?")
            .bind(key)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    pub(crate) async fn gql(&self, query: &str, variables: Value) -> Result<Value, String> {
        self.gql_as(self.user, query, variables).await
    }

    /// A GraphQL request signed in as `user`.
    pub(crate) async fn gql_as(
        &self,
        user: Uuid,
        query: &str,
        variables: Value,
    ) -> Result<Value, String> {
        let request = Request::new(query)
            .variables(Variables::from_json(variables))
            .data(CurrentUser { id: user });
        let response = build_schema(self.engine.clone()).execute(request).await;
        match response.errors.first() {
            Some(error) => Err(error.message.clone()),
            None => Ok(response.data.into_json().unwrap()),
        }
    }

    /// A `NewRelease` for `version` on `app` in the milestone, target `main`,
    /// with `extra` fields laid over it.
    pub(crate) fn new_release(&self, version: &str, extra: Value) -> Value {
        let mut input = json!({
            "milestoneId": self.milestone,
            "repoId": self.app,
            "version": version,
            "target": "main",
        });
        for (key, value) in extra.as_object().unwrap() {
            input[key] = value.clone();
        }
        input
    }

    pub(crate) async fn create(&self, input: Value) -> Result<Value, String> {
        let query = format!(
            "mutation($input: NewRelease!) {{ createRelease(input: $input) {{ {FIELDS} }} }}"
        );
        Ok(self.gql(&query, json!({ "input": input })).await?["createRelease"].clone())
    }

    pub(crate) async fn update(&self, id: &Value, input: Value) -> Result<Value, String> {
        let query = format!("mutation($id: ID!, $input: ReleaseChange!) {{ updateRelease(id: $id, input: $input) {{ {FIELDS} }} }}");
        Ok(self
            .gql(&query, json!({ "id": id, "input": input }))
            .await?["updateRelease"]
            .clone())
    }

    pub(crate) async fn delete(&self, id: &Value) -> Result<Value, String> {
        let query = "mutation($id: ID!) { deleteRelease(id: $id) }";
        Ok(self.gql(query, json!({ "id": id })).await?["deleteRelease"].clone())
    }

    /// `release(id)`; null for an unknown id.
    pub(crate) async fn read(&self, id: &Value) -> Value {
        let query = format!("query($id: ID!) {{ release(id: $id) {{ {FIELDS} }} }}");
        self.gql(&query, json!({ "id": id })).await.unwrap()["release"].clone()
    }

    /// `releases(milestoneId)` for the world's milestone.
    pub(crate) async fn list(&self) -> Value {
        let query = format!(
            "query($milestone: ID!) {{ releases(milestoneId: $milestone) {{ {FIELDS} }} }}"
        );
        self.gql(&query, json!({ "milestone": self.milestone }))
            .await
            .unwrap()["releases"]
            .clone()
    }

    /// How many commit reads GitHub has answered or refused so far.
    pub(crate) fn commit_reads(&self) -> usize {
        let fake = self.fake.lock().unwrap();
        fake.seen
            .iter()
            .filter(|(_, path)| path.contains("/commits/"))
            .count()
    }

    /// How many check-run reads GitHub has been sent so far.
    pub(crate) fn check_run_reads(&self) -> usize {
        let fake = self.fake.lock().unwrap();
        fake.seen
            .iter()
            .filter(|(_, path)| path.ends_with("/check-runs"))
            .count()
    }

    /// Stores a GitHub App whose key can sign, so the connection has a JWT.
    pub(crate) async fn connect_app(&self) {
        let vault = self.engine.vault().unwrap();
        let payload = json!({
            "app_id": vault.seal_string("123").unwrap(),
            "private_key": vault.seal_string(APP_KEY).unwrap(),
        })
        .to_string();
        ConnectorService::new(&self.engine.db)
            .store(PROVIDER, KIND_GITHUB_APP, &payload, None)
            .await
            .unwrap();
    }

    /// A user of no workspace.
    pub(crate) async fn stranger(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into users (id, name, email, created_at) values (?, 'Wren', 'wren@example.test', ?)")
            .bind(id)
            .bind(now_rfc3339())
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        id
    }

    /// `connect_app`, installed on every repository with Contents write.
    pub(crate) async fn connect_publisher(&self) {
        self.connect_app().await;
        self.fake.lock().unwrap().installation =
            Some(json!({ "contents": "write", "metadata": "read" }));
    }

    /// `publishRelease(id)`, every field of the release it answers.
    pub(crate) async fn publish(&self, id: &Value) -> Result<Value, String> {
        self.publish_as(self.user, id).await
    }

    /// `publishRelease(id)` signed in as `user`.
    pub(crate) async fn publish_as(&self, user: Uuid, id: &Value) -> Result<Value, String> {
        let query = format!("mutation($id: ID!) {{ publishRelease(id: $id) {{ {FIELDS} }} }}");
        Ok(self.gql_as(user, &query, json!({ "id": id })).await?["publishRelease"].clone())
    }

    /// The body of every `POST …/releases` GitHub has been sent so far.
    pub(crate) fn posts(&self) -> Vec<Value> {
        self.fake.lock().unwrap().posts.clone()
    }

    pub(crate) fn move_main(&self, to: String) {
        self.fake.lock().unwrap().branches.insert("main".into(), to);
    }

    /// Queued fetch jobs of `repo`.
    pub(crate) async fn fetches(&self, repo: Uuid) -> i64 {
        sqlx::query_scalar("select count(*) from runner_jobs where repo_id = ? and kind = 'fetch' and status = 'queued'")
            .bind(repo)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// Sets a publish column on a stored row directly, as HUL-252 will.
    pub(crate) async fn set_column(&self, id: &Value, column: &str, value: Option<&str>) {
        let id: Uuid = id.as_str().unwrap().parse().unwrap();
        sqlx::query(AssertSqlSafe(format!(
            "update releases set {column} = ? where id = ?"
        )))
        .bind(value)
        .bind(id)
        .execute(&self.engine.db.pool)
        .await
        .unwrap();
    }
}

/// The task keys of a release, in order.
pub(crate) fn keys(release: &Value) -> Vec<String> {
    release["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["issue"]["key"].as_str().unwrap().to_string())
        .collect()
}
