use super::*;
use crate::db::Db;
use crate::services::RunnerJobService;
use std::path::PathBuf;
use std::{env, fs};

/// An engine with one project and one repository whose url is not on
/// GitHub, so a description can only come from the README.
async fn fixture(description: Option<&str>) -> (Engine, Uuid, PathBuf) {
    let directory = env::temp_dir().join(format!("hulahoop-repo-description-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = chrono::Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Shop',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, description, created_at) values (?,?, 'api','/srv/api','1',?,?)")
            .bind(repo).bind(project).bind(description).bind(now)
            .execute(&db.pool).await.unwrap();
    (Engine::new(db), repo, directory)
}

/// Complete a fetch of `repo` whose README's first line is `readme`.
async fn fetched(engine: &Engine, repo: Uuid, readme: Option<&str>) {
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
                "readme_line": readme,
            }),
            None,
        )
        .await
        .unwrap();
}

async fn description(engine: &Engine, repo: Uuid) -> Option<String> {
    sqlx::query_scalar("select description from repos where id = ?")
        .bind(repo)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap()
}

#[test]
fn description_seed_prefers_the_host_description() {
    assert_eq!(
        description_seed(Some("From GitHub."), Some("From the README")),
        "From GitHub."
    );
    assert_eq!(
        description_seed(Some("  \n "), Some("From the README")),
        "From the README"
    );
    assert_eq!(
        description_seed(None, Some("From the README")),
        "From the README"
    );
    assert_eq!(description_seed(Some(""), None), "");
    assert_eq!(description_seed(None, None), "");
}

#[test]
fn description_seed_is_one_line() {
    assert_eq!(
        description_seed(Some("  The billing\n\n  API.  "), None),
        "The billing API."
    );
    assert_eq!(description_seed(None, Some("Web\tclient ")), "Web client");
    let long = "x".repeat(500);
    assert_eq!(description_seed(Some(&long), None).chars().count(), 200);
}

/// A never-described repository takes the README's first line from its
/// first fetch.
#[tokio::test]
async fn a_fetch_seeds_a_null_description_from_the_readme_line() {
    let (engine, repo, directory) = fixture(None).await;
    assert_eq!(description(&engine, repo).await, None);
    fetched(&engine, repo, Some("The billing API.")).await;
    assert_eq!(
        description(&engine, repo).await.as_deref(),
        Some("The billing API.")
    );
    let _ = fs::remove_dir_all(directory);
}

/// Seeding happens once: a later fetch with another README line keeps it.
#[tokio::test]
async fn a_second_fetch_does_not_change_a_seeded_description() {
    let (engine, repo, directory) = fixture(None).await;
    fetched(&engine, repo, Some("First line.")).await;
    fetched(&engine, repo, Some("A newer README.")).await;
    assert_eq!(
        description(&engine, repo).await.as_deref(),
        Some("First line.")
    );
    let _ = fs::remove_dir_all(directory);
}

/// What a person wrote, even an empty description, is never overwritten.
#[tokio::test]
async fn a_description_a_person_set_is_never_overwritten() {
    for set in ["Written by a person.", ""] {
        let (engine, repo, directory) = fixture(Some(set)).await;
        fetched(&engine, repo, Some("From the README")).await;
        assert_eq!(description(&engine, repo).await.as_deref(), Some(set));
        let _ = fs::remove_dir_all(directory);
    }
}
