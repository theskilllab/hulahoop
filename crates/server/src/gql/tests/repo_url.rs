use super::build_schema;
use super::mutation::remote_url_to_clone;
use super::repo_less::as_owner;
use crate::db::Db;
use crate::engine::Engine;
use crate::engine::CLEANUP_MOVED;
use chrono::Utc;
use hulahoop_core::contract;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

#[test]
fn only_urls_jj_can_clone_are_accepted() {
    for url in [
        "https://github.com/acme/app.git",
        "http://git.local/app",
        "ssh://git@github.com/acme/app",
        "git://git.local/app",
        "file:///srv/app",
        "/srv/repos/app",
        "git@github.com:acme/app.git",
        "  https://github.com/acme/app  ",
    ] {
        assert!(remote_url_to_clone(url).is_ok(), "{url}");
    }
    for url in [
        "",
        "   ",
        "-uhack",
        "--upload-pack=touch /tmp/x",
        "relative/path",
        "github.com:acme/app",
        "@host:path",
        "user@:path",
        "user@host:",
        "https://",
        "ftp://host/app",
        "https://host/app\nmore",
    ] {
        assert!(remote_url_to_clone(url).is_err(), "{url:?}");
    }
}

async fn workspace_with_repo(name: &str) -> (Arc<Engine>, Uuid, Uuid, Uuid, PathBuf) {
    let directory = env::temp_dir().join(format!("hulahoop-{name}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'App',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, base_revision, contract_version, created_at) values (?,?, 'repo','/srv/old','abc','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    (
        Arc::new(Engine::new(db)),
        workspace,
        project,
        repo,
        directory,
    )
}

async fn job_kinds(engine: &Engine) -> Vec<(String, String)> {
    sqlx::query_as("select kind, payload from runner_jobs order by created_at")
        .fetch_all(&engine.db.pool)
        .await
        .unwrap()
}

/// A new url forgets the old mirror and the base learned from it, and
/// fetches again; the same url, or one that is not a url, changes nothing.
#[tokio::test]
async fn a_new_url_forgets_the_mirror() {
    let (engine, _, project, repo, directory) = workspace_with_repo("repo-url").await;
    let schema = build_schema(engine.clone());
    let owner = engine.db.local_user_id().await.unwrap();

    let refused = schema
        .execute(as_owner(
            owner,
            format!(
                r#"mutation {{ updateRepo(id: "{repo}", remoteUrl: "--upload-pack=x") {{ id }} }}"#
            ),
        ))
        .await;
    assert_eq!(refused.errors.len(), 1);
    let refused = schema
            .execute(as_owner(owner, format!(
                r#"mutation {{ addRepo(projectId: "{project}", name: "bad", remoteUrl: "-uhack") {{ id }} }}"#
            )))
            .await;
    assert_eq!(refused.errors.len(), 1);
    let same = schema
        .execute(as_owner(
            owner,
            format!(r#"mutation {{ updateRepo(id: "{repo}", remoteUrl: "/srv/old") {{ id }} }}"#),
        ))
        .await;
    assert!(same.errors.is_empty(), "{:?}", same.errors);
    assert!(job_kinds(&engine).await.is_empty());

    let changed = schema
            .execute(as_owner(owner, format!(
                r#"mutation {{ updateRepo(id: "{repo}", remoteUrl: "https://github.com/acme/app") {{ remoteUrl baseRevision }} }}"#
            )))
            .await;
    assert!(changed.errors.is_empty(), "{:?}", changed.errors);
    let data = changed.data.into_json().unwrap();
    assert_eq!(
        data["updateRepo"]["remoteUrl"],
        "https://github.com/acme/app"
    );
    assert!(data["updateRepo"]["baseRevision"].is_null());
    let kinds: Vec<String> = job_kinds(&engine)
        .await
        .into_iter()
        .map(|(kind, _)| kind)
        .collect();
    assert_eq!(kinds, ["forget_mirror", "fetch"]);

    let _ = fs::remove_dir_all(directory);
}

/// A task that moves to another project leaves its checkout behind, and a
/// runner job deletes it; moving back before that keeps it.
#[tokio::test]
async fn moving_a_task_cleans_up_its_old_checkout() {
    let (engine, workspace, project, _, directory) = workspace_with_repo("move-cleanup").await;
    let other = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Other',?)",
    )
    .bind(other)
    .bind(workspace)
    .bind(Utc::now())
    .execute(&engine.db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'other','/srv/other','1',?)")
            .bind(Uuid::now_v7()).bind(other).bind(Utc::now()).execute(&engine.db.pool).await.unwrap();
    let schema = build_schema(engine.clone());
    let owner = engine.db.local_user_id().await.unwrap();
    let filed = schema
            .execute(as_owner(owner, format!(
                r#"mutation {{ createIssue(projectId: "{project}", title: "Button", body: "") {{ id }} }}"#
            )))
            .await;
    let id = filed.data.into_json().unwrap()["createIssue"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let issue = Uuid::parse_str(&id).unwrap();

    let moved = schema
        .execute(as_owner(
            owner,
            format!(r#"mutation {{ updateIssue(id: "{id}", projectId: "{other}") {{ id }} }}"#),
        ))
        .await;
    assert!(moved.errors.is_empty(), "{:?}", moved.errors);
    let jobs = job_kinds(&engine).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].0, "cleanup");
    let payload: serde_json::Value = serde_json::from_str(&jobs[0].1).unwrap();
    let old = contract::checkout_dir(&engine.db.data_dir, &project.to_string(), &issue);
    assert_eq!(payload["checkout"].as_str(), old.to_str());
    assert_eq!(payload["reason"], CLEANUP_MOVED);

    let back = schema
        .execute(as_owner(
            owner,
            format!(r#"mutation {{ updateIssue(id: "{id}", projectId: "{project}") {{ id }} }}"#),
        ))
        .await;
    assert!(back.errors.is_empty(), "{:?}", back.errors);
    let jobs = job_kinds(&engine).await;
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    let payload: serde_json::Value = serde_json::from_str(&jobs[0].1).unwrap();
    assert_ne!(payload["checkout"].as_str(), old.to_str());

    let _ = fs::remove_dir_all(directory);
}

/// A person's description is stored as one line, and an emptied one is
/// stored as empty rather than forgotten, so a fetch never seeds over it.
#[tokio::test]
async fn a_repository_description_is_stored_as_one_line() {
    let (engine, _, _, repo, directory) = workspace_with_repo("repo-description").await;
    let schema = build_schema(engine.clone());
    let owner = engine.db.local_user_id().await.unwrap();

    let described = schema
            .execute(as_owner(owner, format!(
                r#"mutation {{ updateRepo(id: "{repo}", description: "  The billing\n\n API.  ") {{ description }} }}"#
            )))
            .await;
    assert!(described.errors.is_empty(), "{:?}", described.errors);
    assert_eq!(
        described.data.into_json().unwrap()["updateRepo"]["description"],
        "The billing API."
    );
    let stored: Option<String> = sqlx::query_scalar("select description from repos where id = ?")
        .bind(repo)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(stored.as_deref(), Some("The billing API."));

    // Renaming alone leaves the description as it was.
    let renamed = schema
        .execute(as_owner(
            owner,
            format!(
                r#"mutation {{ updateRepo(id: "{repo}", name: "billing") {{ description }} }}"#
            ),
        ))
        .await;
    assert!(renamed.errors.is_empty(), "{:?}", renamed.errors);
    assert_eq!(
        renamed.data.into_json().unwrap()["updateRepo"]["description"],
        "The billing API."
    );

    let emptied = schema
        .execute(as_owner(
            owner,
            format!(
                r#"mutation {{ updateRepo(id: "{repo}", description: "") {{ description }} }}"#
            ),
        ))
        .await;
    assert!(emptied.errors.is_empty(), "{:?}", emptied.errors);
    let stored: Option<String> = sqlx::query_scalar("select description from repos where id = ?")
        .bind(repo)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(
        stored.as_deref(),
        Some(""),
        "an emptied description became NULL"
    );

    let _ = fs::remove_dir_all(directory);
}

/// A project left with one repository stops keeping reference copies, so
/// unlinking down to one queues a fetch of the one that is left; unlinking
/// from three to two does not.
#[tokio::test]
async fn unlinking_down_to_one_repository_queues_a_fetch_of_the_last() {
    let (engine, _, project, first, directory) = workspace_with_repo("unlink-to-one").await;
    let (second, third) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, name) in [(second, "second"), (third, "third")] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,?,?,'1',?)")
                .bind(id).bind(project).bind(name).bind(format!("/srv/{name}")).bind(Utc::now())
                .execute(&engine.db.pool).await.unwrap();
    }
    let schema = build_schema(engine.clone());
    let owner = engine.db.local_user_id().await.unwrap();

    let unlinked = schema
        .execute(as_owner(
            owner,
            format!(r#"mutation {{ unlinkRepo(id: "{third}") {{ id }} }}"#),
        ))
        .await;
    assert!(unlinked.errors.is_empty(), "{:?}", unlinked.errors);
    assert!(
        job_kinds(&engine).await.is_empty(),
        "two repositories are left, and still keep their reference copies"
    );

    let unlinked = schema
        .execute(as_owner(
            owner,
            format!(r#"mutation {{ unlinkRepo(id: "{second}") {{ id }} }}"#),
        ))
        .await;
    assert!(unlinked.errors.is_empty(), "{:?}", unlinked.errors);
    let jobs: Vec<(Option<Uuid>, String)> =
        sqlx::query_as("select repo_id, kind from runner_jobs order by created_at")
            .fetch_all(&engine.db.pool)
            .await
            .unwrap();
    assert_eq!(jobs, [(Some(first), "fetch".to_string())]);

    let _ = fs::remove_dir_all(directory);
}

/// With no GitHub app stored, the installations list is empty and asks
/// GitHub nothing.
#[tokio::test]
async fn github_installations_is_empty_without_an_app() {
    let directory = env::temp_dir().join(format!("hulahoop-gql-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    let engine = Arc::new(Engine::new(db));
    let owner = engine.db.local_user_id().await.unwrap();
    let schema = build_schema(engine);
    let response = schema
            .execute(as_owner(
                owner,
                "query { githubInstallations { id account accountType allRepositories suspended permissions { key name needed granted ok serves } } }".to_string(),
            ))
            .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    assert_eq!(
        response.data.into_json().unwrap()["githubInstallations"],
        serde_json::json!([])
    );
    let _ = fs::remove_dir_all(directory);
}
