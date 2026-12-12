use super::*;
use crate::connectors::KIND_GITHUB_APP;
use crate::db::Db;
use crate::github::PROVIDER;
use crate::services::{ConnectorService, RunnerJobService};
use axum::http::StatusCode;
use axum::routing;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;

async fn engine() -> (Engine, PathBuf) {
    let directory = env::temp_dir().join(format!("hulahoop-agenttoken-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    (Engine::new(db), directory)
}

fn repo(remote: Option<&str>) -> Repo {
    Repo {
        id: Uuid::now_v7(),
        project_id: Uuid::now_v7(),
        name: "widgets".into(),
        remote_url: remote.map(str::to_string),
        vcs: "jj".into(),
        base_revision: None,
        base_bookmark: "main".into(),
        contract: String::new(),
        contract_version: "1".into(),
        fetched_at: None,
        created_at: chrono::Utc::now(),
        description: None,
        environment: None,
        setup_command: String::new(),
        format_command: String::new(),
        command_files: String::new(),
        commands_recorded_at: None,
        cache_variables: String::new(),
        onboarded_at: None,
        base_empty: false,
    }
}

#[tokio::test]
async fn a_repo_less_run_gets_no_agent_token() {
    let (engine, directory) = engine().await;
    assert_eq!(engine.agent_github_token(None).await, None);
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_repo_without_a_github_remote_gets_no_agent_token() {
    let (engine, directory) = engine().await;
    for remote in [None, Some("https://gitlab.com/o/r.git"), Some("not a url")] {
        assert_eq!(engine.agent_github_token(Some(&repo(remote))).await, None);
    }
    let _ = fs::remove_dir_all(directory);
}

const KEY: &str = include_str!("../../../tests/fixtures/github_app_key.pem");

/// A fake GitHub that finds an installation and answers every access-token
/// request with `status`.
async fn fake_github(status: u16) -> String {
    let code = StatusCode::from_u16(status).unwrap();
    let app = axum::Router::new()
        .route(
            "/repos/{owner}/{repo}/installation",
            routing::get(|| async { axum::Json(serde_json::json!({ "id": 77 })) }),
        )
        .route(
            "/app/installations/{id}/access_tokens",
            routing::post(move || async move {
                (
                    code,
                    axum::Json(
                        serde_json::json!({ "token": "ghs_installation", "message": "refused" }),
                    ),
                )
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

async fn engine_with_app(status: u16) -> (Engine, PathBuf) {
    let (mut engine, directory) = engine().await;
    let vault = engine.vault().unwrap();
    let payload = Engine::sealed_payload(&[
        ("app_id", vault.seal_string("123").unwrap()),
        ("private_key", vault.seal_string(KEY).unwrap()),
    ]);
    ConnectorService::new(&engine.db)
        .store(PROVIDER, KIND_GITHUB_APP, &payload, None)
        .await
        .unwrap();
    engine.github_api = fake_github(status).await;
    (engine, directory)
}

#[tokio::test]
async fn a_github_repo_gets_the_installation_token_not_the_app_jwt() {
    let (engine, directory) = engine_with_app(201).await;
    let repo = repo(Some("https://github.com/acme/widgets"));
    let token = engine.agent_github_token(Some(&repo)).await;
    assert_eq!(token.as_deref(), Some("ghs_installation"));
    let jwt = engine.github_token().await.unwrap().unwrap();
    assert_ne!(token.unwrap(), jwt);
    assert_eq!(jwt.matches('.').count(), 2);
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_refused_mint_gives_no_agent_token() {
    let (engine, directory) = engine_with_app(422).await;
    let repo = repo(Some("https://github.com/acme/widgets"));
    assert_eq!(engine.agent_github_token(Some(&repo)).await, None);
    let _ = fs::remove_dir_all(directory);
}

/// A fake GitHub that mints an installation token and describes the
/// repository `acme/widgets`.
async fn fake_github_describing(description: &'static str) -> String {
    let app = axum::Router::new()
        .route(
            "/repos/{owner}/{repo}/installation",
            routing::get(|| async { axum::Json(serde_json::json!({ "id": 77 })) }),
        )
        .route(
            "/app/installations/{id}/access_tokens",
            routing::post(|| async {
                (
                    StatusCode::CREATED,
                    axum::Json(serde_json::json!({ "token": "ghs_installation" })),
                )
            }),
        )
        .route(
            "/repos/{owner}/{repo}",
            routing::get(move || async move {
                axum::Json(serde_json::json!({
                    "full_name": "acme/widgets",
                    "description": description,
                }))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

/// A GitHub repository's description is seeded from GitHub, ahead of the
/// README's first line, when its first fetch completes.
#[tokio::test]
async fn a_fetch_seeds_the_description_from_github() {
    let (mut engine, directory) = engine_with_app(201).await;
    engine.github_api = fake_github_describing("  Widgets,\n made to order.  ").await;
    let workspace: Uuid = sqlx::query_scalar("select id from workspaces limit 1")
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Acme',?)")
        .bind(project)
        .bind(workspace)
        .bind(chrono::Utc::now())
        .execute(&engine.db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'widgets','https://github.com/acme/widgets','1',?)")
            .bind(repo).bind(project).bind(chrono::Utc::now())
            .execute(&engine.db.pool).await.unwrap();
    let job = RunnerJobService::new(&engine.db)
        .queue(repo, None, "fetch", serde_json::json!({}))
        .await
        .unwrap();
    sqlx::query("update runner_jobs set status = 'running' where id = ?")
        .bind(job)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    engine
        .complete_job(
            job,
            serde_json::json!({
                "base_revision": "abc123",
                "compared_with": "",
                "readme_line": "From the README",
            }),
            None,
        )
        .await
        .unwrap();
    let description: Option<String> =
        sqlx::query_scalar("select description from repos where id = ?")
            .bind(repo)
            .fetch_one(&engine.db.pool)
            .await
            .unwrap();
    assert_eq!(description.as_deref(), Some("Widgets, made to order."));
    let _ = fs::remove_dir_all(directory);
}

/// A fake GitHub that lists one installation, and counts the listings.
async fn fake_installations(calls: Arc<AtomicUsize>) -> String {
    let app = axum::Router::new().route(
            "/app/installations",
            routing::get(move || {
                let calls = calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    axum::Json(serde_json::json!([{
                        "id": 77,
                        "account": {"login": "acme", "type": "Organization"},
                        "repository_selection": "selected",
                        "suspended_at": null,
                        "permissions": {"contents": "write", "pull_requests": "write", "metadata": "read"}
                    }]))
                }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

#[tokio::test]
async fn the_stored_apps_installations_are_read_from_the_engines_github() {
    let calls = Arc::new(AtomicUsize::new(0));

    let (mut with_app, directory) = engine_with_app(201).await;
    with_app.github_api = fake_installations(calls.clone()).await;
    let found = with_app.github_installations().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].account, "acme");
    assert!(!found[0].all_repositories);
    let workflows = found[0]
        .permissions
        .iter()
        .find(|p| p.key == "workflows")
        .unwrap();
    assert!(!workflows.ok);
    let contents = found[0]
        .permissions
        .iter()
        .find(|p| p.key == "contents")
        .unwrap();
    assert!(contents.ok);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let _ = fs::remove_dir_all(directory);

    let (mut bare, directory) = engine().await;
    bare.github_api = fake_installations(calls.clone()).await;
    assert!(bare.github_installations().await.unwrap().is_empty());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "an engine without an app asked GitHub"
    );
    let _ = fs::remove_dir_all(directory);
}
