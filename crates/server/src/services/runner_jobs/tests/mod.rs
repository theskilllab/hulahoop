use super::*;
use crate::services::projects::NewProject;
use crate::services::repos::NewRepo;
use crate::services::{ProjectService, RepoService};
use crate::tenancy::PROJECT_COLORS;
use serde_json::json;
use std::env;

/// An empty database with one repository to queue jobs for.
async fn repository() -> (Db, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-jobs-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace_id = db.seed_local().await.unwrap();
    let project_id = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id: project_id,
            workspace_id,
            name: "Bali",
            prefix: "BAL",
            color: PROJECT_COLORS[0],
        },
    )
    .await
    .unwrap();
    let repo = RepoService::create_in(
        &mut tx,
        NewRepo {
            project_id,
            name: "app",
            remote_url: "https://github.com/example/thing",
            vcs: "jj",
            base_bookmark: "main",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (db, repo)
}

#[tokio::test]
async fn a_queued_job_is_claimed_once_and_finished_once() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let id = jobs.queue(repo, None, "fetch", json!({})).await.unwrap();
    assert_eq!(jobs.get(id).await.unwrap().status, "queued");

    let claimed = jobs.claim(false).await.unwrap().expect("the job is ready");
    assert_eq!((claimed.id, claimed.status.as_str()), (id, "running"));
    assert!(
        jobs.claim(false).await.unwrap().is_none(),
        "nothing else is queued"
    );

    let mut tx = db.pool.begin().await.unwrap();
    let result = json!({"ok": true});
    assert!(
        RunnerJobService::finish_in(&mut tx, id, "succeeded", &result, None)
            .await
            .unwrap()
    );
    assert!(
        !RunnerJobService::finish_in(&mut tx, id, "failed", &result, Some("late"))
            .await
            .unwrap(),
        "a finished job is not finished again"
    );
    tx.commit().await.unwrap();
    let done = jobs.get(id).await.unwrap();
    assert_eq!(done.status, "succeeded");
    assert_eq!(done.error, None);
}

#[tokio::test]
async fn lumis_questions_and_other_jobs_are_claimed_apart() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let fetch = jobs.queue(repo, None, "fetch", json!({})).await.unwrap();
    let question = jobs.queue(repo, None, "lumi", json!({})).await.unwrap();

    assert_eq!(jobs.claim(true).await.unwrap().unwrap().id, question);
    assert_eq!(jobs.claim(false).await.unwrap().unwrap().id, fetch);
    assert!(jobs.claim(true).await.unwrap().is_none());
    // The claimed question is not stale yet; it is once the cutoff passes it.
    assert!(jobs
        .stale_lumi("2000-01-01T00:00:00+00:00")
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        jobs.stale_lumi("2999-01-01T00:00:00+00:00").await.unwrap(),
        [question]
    );
}

#[tokio::test]
async fn a_second_preflight_of_the_same_agent_is_seen_as_pending() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let (agent, other) = (Uuid::now_v7(), Uuid::now_v7());
    assert!(!jobs.preflight_pending(repo, agent).await.unwrap());
    jobs.queue(repo, None, "preflight", json!({"agent_id": agent}))
        .await
        .unwrap();
    assert!(jobs.preflight_pending(repo, agent).await.unwrap());
    assert!(!jobs.preflight_pending(repo, other).await.unwrap());
}

#[tokio::test]
async fn a_job_keeps_the_login_it_was_issued() {
    let (db, repo) = repository().await;
    let jobs = RunnerJobService::new(&db);
    let id = jobs.queue(repo, None, "lumi", json!({})).await.unwrap();
    assert!(jobs.issued_login(Uuid::now_v7()).await.unwrap().is_none());

    jobs.set_issued_login(id, Some(r#"{"connector":"x"}"#.into()))
        .await
        .unwrap();
    let issued = jobs.issued_login(id).await.unwrap().unwrap();
    assert_eq!(issued.kind, "lumi");
    assert_eq!(issued.status, "queued");
    assert_eq!(
        issued.credential_refresh.as_deref(),
        Some(r#"{"connector":"x"}"#)
    );
}
