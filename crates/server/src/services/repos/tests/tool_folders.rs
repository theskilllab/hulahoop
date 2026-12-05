//! A repository's tool folders and cache variables: what may be recorded,
//! how a run asks for a folder, and how a person decides it.

use super::{attach, person, project, run_in};
use crate::db::Db;
use crate::model::Repo;
use crate::services::repos::settings::Edit;
use crate::services::repos::tool_folders::{Asked, Asking, ToolFolder};
use crate::services::testing::TestDb;
use crate::services::RepoService;
use std::slice;
use uuid::Uuid;

/// A repository whose recorded environment is `environment`, set by a person.
async fn recorded_as(environment: &str) -> (TestDb, Repo, Uuid) {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let owner = person(&db, "Reza").await;
    RepoService::new(&db)
        .set_by_person(
            repo.id,
            owner,
            Edit {
                environment: Some(environment.to_string()),
                ..Edit::default()
            },
        )
        .await
        .unwrap();
    (db, repo, owner)
}

/// The task a run works on.
async fn issue_of(db: &Db, run: Uuid) -> Uuid {
    sqlx::query_scalar("select issue_id from runs where id = ?")
        .bind(run)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

/// What run `run` asks for `path`, with `bin` on the PATH.
async fn asked(db: &Db, run: Uuid, path: &str, why: &str) -> Asked {
    Asked {
        path: path.to_string(),
        on_path: vec!["bin".to_string()],
        why: why.to_string(),
        run_id: run,
        issue_id: issue_of(db, run).await,
    }
}

fn lines(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn state(folder: &ToolFolder) -> String {
    folder.state.to_string()
}

#[tokio::test]
async fn a_folder_a_run_asks_for_waits_for_a_person() {
    let (db, repo, _) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    let run = run_in(&db, repo.id, 1).await;
    let asking = repos
        .ask_for_folder(
            repo.id,
            asked(&db, run, "/opt/go", "the setup command runs go").await,
        )
        .await
        .unwrap();
    let Asking::New(folder) = asking else {
        panic!("a first ask is new: {asking:?}");
    };
    assert_eq!(folder.path, "/opt/go");
    assert_eq!(folder.on_path, ["bin"]);
    assert_eq!(folder.why, "the setup command runs go");
    assert_eq!(state(&folder), "pending");
    assert_eq!(folder.asked_by_run, Some(run));
    assert_eq!(folder.decided_by, None);
    assert_eq!(
        repos.tool_folders(repo.id).await.unwrap(),
        slice::from_ref(&folder)
    );
    assert_eq!(repos.pending_asked_by(run).await.unwrap(), [folder]);
}

#[tokio::test]
async fn a_second_ask_for_the_same_folder_writes_nothing_and_says_where_it_stands() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    let (one, two) = (run_in(&db, repo.id, 1).await, run_in(&db, repo.id, 2).await);
    let Asking::New(folder) = repos
        .ask_for_folder(repo.id, asked(&db, one, "/opt/go", "go").await)
        .await
        .unwrap()
    else {
        panic!("a first ask is new");
    };

    let again = repos
        .ask_for_folder(repo.id, asked(&db, two, "/opt/go", "go again").await)
        .await
        .unwrap();
    assert!(matches!(again, Asking::Waiting), "{again:?}");
    assert_eq!(repos.tool_folders(repo.id).await.unwrap().len(), 1);
    assert!(repos.pending_asked_by(two).await.unwrap().is_empty());

    repos
        .decide_tool_folder(folder.id, owner, true)
        .await
        .unwrap();
    let approved = repos
        .ask_for_folder(repo.id, asked(&db, two, "/opt/go", "go").await)
        .await
        .unwrap();
    assert!(matches!(approved, Asking::Approved), "{approved:?}");

    repos
        .decide_tool_folder(folder.id, owner, false)
        .await
        .unwrap();
    let refused = repos
        .ask_for_folder(repo.id, asked(&db, two, "/opt/go", "go").await)
        .await
        .unwrap();
    assert!(matches!(refused, Asking::Refused), "{refused:?}");
    assert_eq!(repos.tool_folders(repo.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_person_decides_a_folder_and_is_named_for_it() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    let run = run_in(&db, repo.id, 1).await;
    let Asking::New(folder) = repos
        .ask_for_folder(repo.id, asked(&db, run, "/opt/go", "go").await)
        .await
        .unwrap()
    else {
        panic!("a first ask is new");
    };
    let decided = repos
        .decide_tool_folder(folder.id, owner, true)
        .await
        .unwrap();
    assert_eq!(state(&decided), "approved");
    assert_eq!(decided.decided_by, Some(owner));
    assert!(decided.decided_at.is_some());
    assert!(repos.pending_asked_by(run).await.unwrap().is_empty());

    repos.remove_tool_folder(folder.id).await.unwrap();
    assert!(repos.tool_folders(repo.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_folder_a_person_adds_is_approved_by_that_act() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    let added = repos
        .add_tool_folder(repo.id, owner, "/opt/node", &lines(&["bin", "."]), "")
        .await
        .unwrap();
    assert_eq!(state(&added), "approved");
    assert_eq!(added.decided_by, Some(owner));
    assert_eq!(added.on_path, ["bin", "."]);
    assert_eq!(added.why, "", "a person need not say why");

    // A folder a run asked for, then added by a person, is approved.
    let run = run_in(&db, repo.id, 1).await;
    repos
        .ask_for_folder(repo.id, asked(&db, run, "/opt/go", "go").await)
        .await
        .unwrap();
    let over = repos
        .add_tool_folder(repo.id, owner, "/opt/go", &lines(&["bin"]), "")
        .await
        .unwrap();
    assert_eq!(state(&over), "approved");
    assert_eq!(repos.tool_folders(repo.id).await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_path_of_the_wrong_form_is_refused() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    let long = format!("/{}", "a".repeat(1024));
    for path in [
        "opt/go",
        "",
        "/",
        "/opt/go/",
        "/opt/./go",
        "/opt/../etc",
        long.as_str(),
    ] {
        assert!(
            repos
                .add_tool_folder(repo.id, owner, path, &lines(&["bin"]), "")
                .await
                .is_err(),
            "{path:?} is refused"
        );
    }
    assert!(repos.tool_folders(repo.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_entry_on_path_of_the_wrong_form_is_refused() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    for on_path in [
        lines(&["/usr/bin"]),
        lines(&["../bin"]),
        lines(&["bin/../.."]),
        lines(&[""]),
        (0..17).map(|n| format!("bin{n}")).collect(),
    ] {
        assert!(
            repos
                .add_tool_folder(repo.id, owner, "/opt/go", &on_path, "")
                .await
                .is_err(),
            "{on_path:?} is refused"
        );
    }
    let sixteen: Vec<String> = (0..16).map(|n| format!("bin{n}")).collect();
    repos
        .add_tool_folder(repo.id, owner, "/opt/go", &sixteen, "")
        .await
        .unwrap();
}

#[tokio::test]
async fn a_run_must_say_why_and_briefly() {
    let (db, repo, _) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    let run = run_in(&db, repo.id, 1).await;
    let long = "x".repeat(501);
    for why in ["", "   ", long.as_str()] {
        assert!(
            repos
                .ask_for_folder(repo.id, asked(&db, run, "/opt/go", why).await)
                .await
                .is_err(),
            "why {:?} is refused",
            why.len()
        );
    }
    assert!(repos.tool_folders(repo.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_repository_has_at_most_thirty_two_folders() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    for n in 0..32 {
        repos
            .add_tool_folder(repo.id, owner, &format!("/opt/t{n}"), &lines(&["bin"]), "")
            .await
            .unwrap();
    }
    assert!(repos
        .add_tool_folder(repo.id, owner, "/opt/t32", &lines(&["bin"]), "")
        .await
        .is_err());
    let run = run_in(&db, repo.id, 1).await;
    assert!(repos
        .ask_for_folder(repo.id, asked(&db, run, "/opt/t33", "go").await)
        .await
        .is_err());
}

/// A flake repository gets no readable folders.
#[tokio::test]
async fn a_flake_repository_refuses_both_add_and_ask() {
    let (db, repo, owner) = recorded_as("flake").await;
    let repos = RepoService::new(&db);
    assert!(repos
        .add_tool_folder(repo.id, owner, "/opt/go", &lines(&["bin"]), "")
        .await
        .is_err());
    let run = run_in(&db, repo.id, 1).await;
    assert!(repos
        .ask_for_folder(repo.id, asked(&db, run, "/opt/go", "go").await)
        .await
        .is_err());
    assert!(repos.tool_folders(repo.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_repository_with_no_environment_recorded_refuses_a_folder() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let owner = person(&db, "Reza").await;
    let error = RepoService::new(&db)
        .add_tool_folder(repo.id, owner, "/opt/go", &lines(&["bin"]), "")
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("this repository's environment is not recorded yet"),
        "{error}"
    );
}

#[tokio::test]
async fn a_person_sets_cache_variables_and_is_named_for_them() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    repos
        .set_by_person(
            repo.id,
            owner,
            Edit {
                cache_variables: Some("GOMODCACHE\nE2E_CACHE\nGOMODCACHE\n".to_string()),
                ..Edit::default()
            },
        )
        .await
        .unwrap();
    let stored = repos.get(repo.id).await.unwrap();
    assert_eq!(stored.cache_variables, "GOMODCACHE\nE2E_CACHE");
    let recording = repos
        .recordings(repo.id)
        .await
        .unwrap()
        .into_iter()
        .find(|recording| recording.field == "cache_variables")
        .expect("a recording of the cache variables");
    assert!(recording.by_person());
}

#[tokio::test]
async fn a_cache_variable_of_the_wrong_form_is_refused() {
    let (db, repo, owner) = recorded_as("host").await;
    let repos = RepoService::new(&db);
    let long = format!("A{}", "B".repeat(64));
    let seventeen: Vec<String> = (0..17).map(|n| format!("CACHE_{n}")).collect();
    let seventeen = seventeen.join("\n");
    for names in [
        "gomodcache",
        "1CACHE",
        "GO-CACHE",
        "HULAHOOP_CACHE",
        long.as_str(),
        seventeen.as_str(),
    ] {
        assert!(
            repos
                .set_by_person(
                    repo.id,
                    owner,
                    Edit {
                        cache_variables: Some(names.to_string()),
                        ..Edit::default()
                    },
                )
                .await
                .is_err(),
            "{names:?} is refused"
        );
    }
    assert_eq!(repos.get(repo.id).await.unwrap().cache_variables, "");
}
