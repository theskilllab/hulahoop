//! Recording a repository's environment and commands: each run's recording
//! replaces the one before, and never a person's.

use super::{attach, person, project, run_in};
use crate::services::repos::onboarding::{Found, Kept};
use crate::services::repos::settings::Edit;
use crate::services::{IssueService, RepoService};
use uuid::Uuid;

fn found(environment: &str, setup: &str, format: &str, files: &[&str]) -> Found {
    Found {
        environment: environment.into(),
        setup: setup.into(),
        format: format.into(),
        files: files.iter().map(|file| file.to_string()).collect(),
    }
}

#[tokio::test]
async fn a_repository_added_now_records_nothing_yet() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    assert_eq!(repo.environment, None);
    assert_eq!(repo.commands_recorded_at, None);
    assert_eq!(repo.onboarded_at, None);
    assert_eq!(
        RepoService::new(&db).environments_in_use().await.unwrap(),
        Some(Vec::new())
    );
}

#[tokio::test]
async fn a_later_runs_recording_replaces_an_earlier_one() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let (one, two) = (run_in(&db, repo.id, 1).await, run_in(&db, repo.id, 2).await);
    let kept = repos
        .record_found(
            repo.id,
            &found("flake", "just setup", "just fmt", &["justfile"]),
            one,
        )
        .await
        .unwrap();
    assert!(kept.is_empty());
    repos
        .record_found(repo.id, &found("host", "make deps", "", &["Makefile"]), two)
        .await
        .unwrap();

    let recorded = repos.get(repo.id).await.unwrap();
    assert_eq!(recorded.environment.as_deref(), Some("host"));
    assert_eq!(recorded.setup_command, "make deps");
    assert_eq!(recorded.format_command, "", "an empty format is none");
    assert_eq!(recorded.gated_files(), ["Makefile"]);
    assert!(recorded.commands_recorded_at.is_some());
    let by: Vec<_> = repos
        .recordings(repo.id)
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.field, r.set_by, r.run_id))
        .collect();
    assert_eq!(
        by,
        [
            ("environment".to_string(), "run".to_string(), Some(two)),
            ("setup".to_string(), "run".to_string(), Some(two)),
            ("format".to_string(), "run".to_string(), Some(two)),
        ]
    );
}

#[tokio::test]
async fn an_upgrade_recording_is_replaced_and_a_persons_is_kept() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let owner = person(&db, "Reza").await;
    repos
        .set_by_person(
            repo.id,
            owner,
            Edit {
                setup: Some("make deps".into()),
                ..Edit::default()
            },
        )
        .await
        .unwrap();
    sqlx::query("insert into repo_recordings (repo_id, field, set_by, set_at) values (?, 'environment', 'upgrade', '2026-01-01T00:00:00Z')")
        .bind(repo.id)
        .execute(&db.pool)
        .await
        .unwrap();
    let run = run_in(&db, repo.id, 1).await;
    let kept = repos
        .record_found(repo.id, &found("host", "make setup", "make fmt", &[]), run)
        .await
        .unwrap();
    assert_eq!(
        kept,
        [Kept {
            field: "setup",
            value: "make deps".into()
        }]
    );
    let recorded = repos.get(repo.id).await.unwrap();
    assert_eq!(recorded.environment.as_deref(), Some("host"));
    assert_eq!(recorded.setup_command, "make deps");
    assert_eq!(recorded.format_command, "make fmt");
}

#[tokio::test]
async fn a_command_too_long_records_nothing() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let run = run_in(&db, repo.id, 1).await;
    let long = "x".repeat(5000);
    assert!(repos
        .record_found(repo.id, &found("host", &long, "", &[]), run)
        .await
        .is_err());
    assert!(repos.recordings(repo.id).await.unwrap().is_empty());
}

/// Only a recording by a run of the task, or a person's, proves the task's
/// onboarding recorded the repository.
#[tokio::test]
async fn a_recording_proves_only_its_own_tasks_work() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let (one, two) = (run_in(&db, repo.id, 1).await, run_in(&db, repo.id, 2).await);
    let issue_of = |run: Uuid| {
        let db = &db;
        async move {
            sqlx::query_scalar::<_, Uuid>("select issue_id from runs where id = ?")
                .bind(run)
                .fetch_one(&db.pool)
                .await
                .unwrap()
        }
    };
    let (first, second) = (issue_of(one).await, issue_of(two).await);
    assert!(!repos.recorded_for_task(repo.id, first).await.unwrap());
    repos
        .record_found(repo.id, &found("host", "", "", &[]), one)
        .await
        .unwrap();
    assert!(repos.recorded_for_task(repo.id, first).await.unwrap());
    assert!(!repos.recorded_for_task(repo.id, second).await.unwrap());
}

#[tokio::test]
async fn two_callers_file_one_onboarding_task() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let workspace: Uuid = sqlx::query_scalar("select workspace_id from projects where id = ?")
        .bind(project)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let issues = IssueService::new(&db);
    let first = issues
        .create_onboarding(workspace, &repo, 1, "BAL-1")
        .await
        .unwrap()
        .expect("the first call files the task");
    assert_eq!(
        issues
            .create_onboarding(workspace, &repo, 2, "BAL-2")
            .await
            .unwrap(),
        None
    );
    let task = issues.onboarding_of(repo.id).await.unwrap().unwrap();
    assert_eq!(task.id, first);
    assert_eq!(task.status, "in_progress");
    assert_eq!(task.onboards_repo_id, Some(repo.id));

    let repos = RepoService::new(&db);
    repos.mark_onboarded(repo.id).await.unwrap();
    assert!(repos.get(repo.id).await.unwrap().onboarded_at.is_some());
}
