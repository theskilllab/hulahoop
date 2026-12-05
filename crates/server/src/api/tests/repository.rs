//! The envelope's `repository` section, and the endpoint through which a run
//! records what it found where the repository records nothing yet.

use super::{build_run_spec, ApiState};
use crate::api::repository::{record, section, Found};
use crate::db::{now_rfc3339, Db};
use crate::engine::Engine;
use crate::model::Run;
use crate::services::repos::settings::Edit;
use crate::services::repos::tool_folders::Asked;
use crate::services::RepoService;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

struct Fixture {
    state: Arc<ApiState>,
    directory: PathBuf,
    repo: Uuid,
    with_repo: Uuid,
    without_repo: Uuid,
}

/// One repository, recorded nothing, and two running runs: one in it and one
/// with no repository.
async fn fixture() -> Fixture {
    let directory = env::temp_dir().join(format!("hulahoop-repository-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Env',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','fake','fake',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let mut runs = Vec::new();
    for (number, repo_id) in [(1, Some(repo)), (2, None)] {
        let (issue, run) = (Uuid::now_v7(), Uuid::now_v7());
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(repo_id.map(|_| project)).bind(repo_id)
            .bind(format!("ENV-{number}")).bind(number).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
        let artifacts = directory.join(run.to_string());
        fs::create_dir_all(&artifacts).unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt',?,'running','fake',?)")
            .bind(run).bind(issue).bind(repo_id).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(&db.pool).await.unwrap();
        runs.push(run);
    }
    let state = Arc::new(ApiState {
        engine: Arc::new(Engine::new(db)),
        token: "runner-token".into(),
        runner_id_default: "runner".into(),
    });
    Fixture {
        state,
        directory,
        repo,
        with_repo: runs[0],
        without_repo: runs[1],
    }
}

fn headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", "Bearer runner-token".parse().unwrap());
    headers
}

async fn spec(fixture: &Fixture, run: Uuid) -> Value {
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run)
        .fetch_one(&fixture.state.engine.db.pool)
        .await
        .unwrap();
    build_run_spec(&fixture.state.engine, &run).await.unwrap()
}

async fn post(fixture: &Fixture, run: Uuid, body: Value) -> Result<Value, String> {
    let body: Found = serde_json::from_value(body).unwrap();
    record(
        State(fixture.state.clone()),
        headers(),
        Path(run),
        Json(body),
    )
    .await
    .map(|Json(reply)| reply)
    .map_err(|(status, _)| status.to_string())
}

#[tokio::test]
async fn an_unrecorded_repository_asks_for_its_files_until_a_run_records_them() {
    let fixture = fixture().await;
    let before = spec(&fixture, fixture.with_repo).await;
    assert_eq!(
        before["repository"],
        json!({
            "environment": null,
            "setup_command": "",
            "format_command": "",
            "fill_from": ["justfile"],
        })
    );

    let justfile = "setup:\n    npm ci\nfmt:\n    npm run fmt\n";
    let reply = post(
        &fixture,
        fixture.with_repo,
        json!({ "environment": "flake", "files": { "justfile": justfile } }),
    )
    .await
    .unwrap();
    let recorded = json!({
        "environment": "flake",
        "setup_command": "just setup",
        "format_command": "just fmt",
    });
    assert_eq!(reply, recorded);
    assert_eq!(
        spec(&fixture, fixture.with_repo).await["repository"],
        recorded
    );
    let repo = RepoService::new(&fixture.state.engine.db)
        .get(fixture.repo)
        .await
        .unwrap();
    assert_eq!(repo.gated_files(), ["justfile"]);
    let _ = fs::remove_dir_all(&fixture.directory);
}

#[tokio::test]
async fn a_second_post_changes_nothing_and_answers_the_first_record() {
    let fixture = fixture().await;
    post(
        &fixture,
        fixture.with_repo,
        json!({ "environment": "host", "files": {} }),
    )
    .await
    .unwrap();
    let again = post(
        &fixture,
        fixture.with_repo,
        json!({ "environment": "flake", "files": { "justfile": "setup:\n    x\n" } }),
    )
    .await
    .unwrap();
    assert_eq!(
        again,
        json!({ "environment": "host", "setup_command": "", "format_command": "" })
    );
    let _ = fs::remove_dir_all(&fixture.directory);
}

#[tokio::test]
async fn a_run_with_no_repository_has_no_section_and_cannot_record() {
    let fixture = fixture().await;
    assert_eq!(
        spec(&fixture, fixture.without_repo).await["repository"],
        Value::Null
    );
    assert_eq!(section(None), Value::Null);
    let refused = post(
        &fixture,
        fixture.without_repo,
        json!({ "environment": "host", "files": {} }),
    )
    .await;
    assert_eq!(refused.unwrap_err(), "400 Bad Request");
    let _ = fs::remove_dir_all(&fixture.directory);
}

/// Done when 2: what an owner set is what the next run is told, and a run's
/// post after it changes none of it.
#[tokio::test]
async fn an_owners_edit_is_what_the_next_run_uses() {
    let fixture = fixture().await;
    post(
        &fixture,
        fixture.with_repo,
        json!({ "environment": "flake", "files": { "justfile": "setup:\n    x\nfmt:\n    y\n" } }),
    )
    .await
    .unwrap();

    let db = &fixture.state.engine.db;
    let owner = Uuid::now_v7();
    sqlx::query("insert into users (id, name, email, created_at) values (?, 'Reza', null, ?)")
        .bind(owner)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    RepoService::new(db)
        .set_by_person(
            fixture.repo,
            owner,
            Edit {
                environment: Some("host".into()),
                setup: Some("npm ci\nnpm run build".into()),
                format: Some("npm run fmt".into()),
                ..Edit::default()
            },
        )
        .await
        .unwrap();

    let corrected = json!({
        "environment": "host",
        "setup_command": "npm ci\nnpm run build",
        "format_command": "npm run fmt",
    });
    assert_eq!(
        spec(&fixture, fixture.with_repo).await["repository"],
        corrected
    );

    let reply = post(
        &fixture,
        fixture.with_repo,
        json!({ "environment": "flake", "files": { "justfile": "setup:\n    z\n" } }),
    )
    .await
    .unwrap();
    assert_eq!(reply, corrected);
    assert_eq!(
        spec(&fixture, fixture.with_repo).await["repository"],
        corrected
    );
    let _ = fs::remove_dir_all(&fixture.directory);
}

/// Only a folder a person approved reaches a run, with the sub-folders that go
/// on its PATH; the cache variables are sent as a list of names.
#[tokio::test]
async fn the_section_carries_approved_tool_folders_only_and_the_cache_variables() {
    let fixture = fixture().await;
    let db = &fixture.state.engine.db;
    let owner = Uuid::now_v7();
    sqlx::query("insert into users (id, name, email, created_at) values (?, 'Reza', null, ?)")
        .bind(owner)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    let repos = RepoService::new(db);
    repos
        .set_by_person(
            fixture.repo,
            owner,
            Edit {
                environment: Some("host".into()),
                cache_variables: Some("GOMODCACHE\nE2E_CACHE".into()),
                ..Edit::default()
            },
        )
        .await
        .unwrap();
    repos
        .add_tool_folder(
            fixture.repo,
            owner,
            "/opt/go",
            &["bin".to_string(), ".".to_string()],
            "",
        )
        .await
        .unwrap();
    let issue: Uuid = sqlx::query_scalar("select issue_id from runs where id = ?")
        .bind(fixture.with_repo)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    repos
        .ask_for_folder(
            fixture.repo,
            Asked {
                path: "/opt/pending".into(),
                on_path: vec!["bin".into()],
                why: "not decided yet".into(),
                run_id: fixture.with_repo,
                issue_id: issue,
            },
        )
        .await
        .unwrap();

    let section = &spec(&fixture, fixture.with_repo).await["repository"];
    assert_eq!(
        section["tool_folders"],
        json!([{ "path": "/opt/go", "on_path": ["bin", "."] }]),
        "{section}"
    );
    assert_eq!(
        section["cache_variables"],
        json!(["GOMODCACHE", "E2E_CACHE"]),
        "{section}"
    );
    let _ = fs::remove_dir_all(&fixture.directory);
}
