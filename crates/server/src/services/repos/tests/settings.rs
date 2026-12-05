//! Who set a repository's environment and its two commands, and the rule
//! that a run never replaces what a person set.

use super::{attach, person, project, run_in};
use crate::services::repos::settings::{Edit, Recording};
use crate::services::repos::{Commands, RepoService};

/// The recording of `field`, which the test expects to exist.
fn of<'a>(recordings: &'a [Recording], field: &str) -> &'a Recording {
    recordings
        .iter()
        .find(|recording| recording.field == field)
        .unwrap_or_else(|| panic!("no recording of {field}"))
}

fn commands(setup: &str, format: &str) -> Commands {
    Commands {
        setup: setup.into(),
        format: format.into(),
        files: vec!["justfile".into()],
    }
}

fn edit(environment: Option<&str>, setup: Option<&str>, format: Option<&str>) -> Edit {
    Edit {
        environment: environment.map(str::to_string),
        setup: setup.map(str::to_string),
        format: format.map(str::to_string),
        ..Edit::default()
    }
}

#[tokio::test]
async fn a_repository_added_now_has_no_recording() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    assert!(RepoService::new(&db)
        .recordings(repo.id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_runs_record_names_its_agent_and_task() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let run = run_in(&db, repo.id, 12).await;
    let repos = RepoService::new(&db);
    repos
        .record_environment(repo.id, "flake", run)
        .await
        .unwrap();
    repos
        .record_commands(repo.id, &commands("just setup", ""), run)
        .await
        .unwrap();

    let recordings = repos.recordings(repo.id).await.unwrap();
    assert_eq!(recordings.len(), 3);
    for field in ["environment", "setup", "format"] {
        let recording = of(&recordings, field);
        assert_eq!(recording.set_by, "run", "{field}");
        assert_eq!(recording.agent.as_deref(), Some("Developer"), "{field}");
        assert_eq!(recording.issue_key.as_deref(), Some("BAL-12"), "{field}");
        assert_eq!(recording.run_id, Some(run), "{field}");
        assert_eq!(recording.person, None, "{field}");
        assert!(!recording.by_person(), "{field}");
    }
}

/// Done when 3: a command a person set is not replaced by a run.
#[tokio::test]
async fn a_run_after_a_persons_edit_keeps_the_persons_command() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let first = run_in(&db, repo.id, 1).await;
    repos
        .record_environment(repo.id, "flake", first)
        .await
        .unwrap();
    repos
        .record_commands(repo.id, &commands("just setup", "just fmt"), first)
        .await
        .unwrap();

    let reza = person(&db, "Reza").await;
    repos
        .set_by_person(repo.id, reza, edit(None, Some("npm ci"), None))
        .await
        .unwrap();
    let before = repos.recordings(repo.id).await.unwrap();
    let setup = of(&before, "setup");
    assert_eq!(setup.set_by, "person");
    assert_eq!(setup.person.as_deref(), Some("Reza"));
    assert_eq!(setup.run_id, None);
    assert!(setup.by_person());

    let later = run_in(&db, repo.id, 2).await;
    repos
        .record_environment(repo.id, "host", later)
        .await
        .unwrap();
    repos
        .record_commands(repo.id, &commands("make deps", "make fmt"), later)
        .await
        .unwrap();

    let recorded = repos.get(repo.id).await.unwrap();
    assert_eq!(recorded.setup_command, "npm ci");
    assert_eq!(recorded.format_command, "just fmt");
    assert_eq!(recorded.environment.as_deref(), Some("flake"));
    let after = repos.recordings(repo.id).await.unwrap();
    let kept = of(&after, "setup");
    assert_eq!(kept.set_by, "person");
    assert_eq!(kept.person.as_deref(), Some("Reza"));
    assert_eq!(kept.set_at, setup.set_at);
    assert_eq!(of(&after, "format").run_id, Some(first));
}

/// Done when 3, before any run: the first run keeps the person's command
/// and fills only the other.
#[tokio::test]
async fn the_first_run_keeps_a_command_a_person_set_before_it() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let reza = person(&db, "Reza").await;
    repos
        .set_by_person(repo.id, reza, edit(Some("host"), None, Some("cargo fmt")))
        .await
        .unwrap();

    let run = run_in(&db, repo.id, 1).await;
    repos
        .record_environment(repo.id, "flake", run)
        .await
        .unwrap();
    repos
        .record_commands(repo.id, &commands("just setup", "just fmt"), run)
        .await
        .unwrap();

    let recorded = repos.get(repo.id).await.unwrap();
    assert_eq!(recorded.environment.as_deref(), Some("host"));
    assert_eq!(recorded.format_command, "cargo fmt");
    assert_eq!(recorded.setup_command, "just setup");
    let recordings = repos.recordings(repo.id).await.unwrap();
    assert!(of(&recordings, "environment").by_person());
    assert!(of(&recordings, "format").by_person());
    let setup = of(&recordings, "setup");
    assert_eq!(setup.set_by, "run");
    assert_eq!(setup.run_id, Some(run));
}

#[tokio::test]
async fn an_unchanged_value_leaves_its_recording_alone() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let run = run_in(&db, repo.id, 1).await;
    repos
        .record_commands(repo.id, &commands("just setup", "just fmt"), run)
        .await
        .unwrap();
    let reza = person(&db, "Reza").await;
    repos
        .set_by_person(
            repo.id,
            reza,
            edit(None, Some("just setup"), Some("just fmt")),
        )
        .await
        .unwrap();
    let recordings = repos.recordings(repo.id).await.unwrap();
    assert_eq!(of(&recordings, "setup").set_by, "run");
    assert_eq!(of(&recordings, "format").set_by, "run");
}

#[tokio::test]
async fn an_empty_command_on_an_unrecorded_field_is_a_persons_none() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let reza = person(&db, "Reza").await;
    repos
        .set_by_person(repo.id, reza, edit(None, Some(""), None))
        .await
        .unwrap();
    let recordings = repos.recordings(repo.id).await.unwrap();
    assert_eq!(recordings.len(), 1);
    assert!(of(&recordings, "setup").by_person());
    assert_eq!(repos.get(repo.id).await.unwrap().setup_command, "");

    let run = run_in(&db, repo.id, 1).await;
    repos
        .record_commands(repo.id, &commands("just setup", ""), run)
        .await
        .unwrap();
    assert_eq!(repos.get(repo.id).await.unwrap().setup_command, "");
}

#[tokio::test]
async fn a_persons_command_is_kept_with_its_lines_and_without_trailing_space() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let reza = person(&db, "Reza").await;
    repos
        .set_by_person(
            repo.id,
            reza,
            edit(None, Some("npm ci\r\nnpm run build  \n\n"), None),
        )
        .await
        .unwrap();
    assert_eq!(
        repos.get(repo.id).await.unwrap().setup_command,
        "npm ci\nnpm run build"
    );
}

#[tokio::test]
async fn an_unknown_environment_and_an_over_long_command_are_refused() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let repos = RepoService::new(&db);
    let reza = person(&db, "Reza").await;

    let unknown = repos
        .set_by_person(repo.id, reza, edit(Some("docker"), None, None))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        unknown.contains("flake") && unknown.contains("host"),
        "{unknown}"
    );

    let long = "x".repeat(4097);
    assert!(repos
        .set_by_person(repo.id, reza, edit(None, Some(&long), None))
        .await
        .is_err());
    assert!(repos
        .set_by_person(repo.id, reza, edit(None, None, Some(&long)))
        .await
        .is_err());

    let untouched = repos.get(repo.id).await.unwrap();
    assert_eq!(untouched.environment, None);
    assert_eq!(untouched.setup_command, "");
    assert!(repos.recordings(repo.id).await.unwrap().is_empty());
}
