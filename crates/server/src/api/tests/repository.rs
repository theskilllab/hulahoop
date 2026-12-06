//! The envelope's `repository` section: what the repository records, and
//! never a list of files for the runner to fill it from.

use super::{build_run_spec, ApiState};
use crate::db::{now_rfc3339, Db};
use crate::engine::Engine;
use crate::model::Run;
use crate::services::repos::settings::Edit;
use crate::services::repos::tool_folders::Asked;
use crate::services::RepoService;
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

async fn spec(fixture: &Fixture, run: Uuid) -> Value {
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run)
        .fetch_one(&fixture.state.engine.db.pool)
        .await
        .unwrap();
    build_run_spec(&fixture.state.engine, &run).await.unwrap()
}

/// Nothing in the envelope asks the runner to work the commands out: a
/// repository that records nothing is sent nothing, and its onboarding run
/// records what it found.
#[tokio::test]
async fn an_unrecorded_repository_is_sent_no_files_to_fill_from() {
    let fixture = fixture().await;
    assert_eq!(
        spec(&fixture, fixture.with_repo).await["repository"],
        json!({
            "environment": null,
            "setup_command": "",
            "format_command": "",
        })
    );
    let _ = fs::remove_dir_all(&fixture.directory);
}

#[tokio::test]
async fn a_run_with_no_repository_has_no_section() {
    let fixture = fixture().await;
    assert_eq!(
        spec(&fixture, fixture.without_repo).await["repository"],
        Value::Null
    );
    let _ = fs::remove_dir_all(&fixture.directory);
}

/// What an owner set is what the next run is told.
#[tokio::test]
async fn an_owners_edit_is_what_the_next_run_uses() {
    let fixture = fixture().await;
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
