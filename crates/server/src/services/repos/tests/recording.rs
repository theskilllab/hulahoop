//! Recording a repository's environment and commands: once, by the first
//! run that finds them.

use super::{attach, project};
use crate::services::repos::{Commands, RepoService};

#[tokio::test]
async fn a_repository_added_now_records_nothing_yet() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    assert_eq!(repo.environment, None);
    assert_eq!(repo.commands_recorded_at, None);
    assert_eq!(
        RepoService::new(&db).environments_in_use().await.unwrap(),
        Some(Vec::new())
    );
}

#[tokio::test]
async fn the_first_record_is_kept() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let first = Commands {
        setup: "just setup".into(),
        format: "just fmt".into(),
        files: vec!["justfile".into()],
    };
    repos.record_environment(repo.id, "flake").await.unwrap();
    repos.record_commands(repo.id, &first).await.unwrap();
    repos.record_environment(repo.id, "host").await.unwrap();
    repos
        .record_commands(
            repo.id,
            &Commands {
                setup: "make deps".into(),
                ..Commands::default()
            },
        )
        .await
        .unwrap();

    let recorded = repos.get(repo.id).await.unwrap();
    assert_eq!(recorded.environment.as_deref(), Some("flake"));
    assert_eq!(recorded.setup_command, "just setup");
    assert_eq!(recorded.format_command, "just fmt");
    assert_eq!(recorded.gated_files(), ["justfile"]);
    assert!(recorded.commands_recorded_at.is_some());
    assert_eq!(
        repos.environments_in_use().await.unwrap(),
        Some(vec!["flake".to_string()])
    );
}

/// Recorded empty is recorded: a later run does not fill it again.
#[tokio::test]
async fn no_commands_found_is_still_a_record() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    repos
        .record_commands(repo.id, &Commands::default())
        .await
        .unwrap();
    repos
        .record_commands(
            repo.id,
            &Commands {
                setup: "just setup".into(),
                ..Commands::default()
            },
        )
        .await
        .unwrap();
    let recorded = repos.get(repo.id).await.unwrap();
    assert_eq!(recorded.setup_command, "");
    assert!(recorded.commands_recorded_at.is_some());
    assert!(recorded.gated_files().is_empty());
}
