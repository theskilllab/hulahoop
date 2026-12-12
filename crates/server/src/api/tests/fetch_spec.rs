//! A fetch job carries the GitHub app's identity, which the runner makes an
//! empty repository's first commit as.

use super::build_job_spec;
use crate::db::Db;
use crate::engine::Engine;
use crate::services::RunnerJobService;
use chrono::Utc;
use serde_json::json;
use std::{env, fs};
use uuid::Uuid;

const KEY: &str = include_str!("../../../tests/fixtures/github_app_key.pem");

#[tokio::test]
async fn a_fetch_job_carries_the_commit_identity() {
    let directory = env::temp_dir().join(format!("hulahoop-fetch-spec-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Web',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'web','/srv/web','1',?)")
        .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    let mut engine = Engine::new(db);
    // Nothing answers here, so the app's slug stays unknown and no request
    // leaves the machine.
    engine.github_api = "http://127.0.0.1:9".into();
    engine.set_github_app("5834164", KEY).await.unwrap();
    let job = RunnerJobService::new(&engine.db)
        .queue(repo, None, "fetch", json!({}))
        .await
        .unwrap();
    let job = RunnerJobService::new(&engine.db).get(job).await.unwrap();

    let spec = build_job_spec(&engine, &job).await.unwrap();

    assert_eq!(spec["commit_app_id"], "5834164", "{spec}");
    assert!(
        spec.as_object().unwrap().contains_key("commit_app_slug"),
        "{spec}"
    );
    let _ = fs::remove_dir_all(directory);
}
