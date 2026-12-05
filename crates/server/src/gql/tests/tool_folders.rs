//! An owner adds, decides and removes a repository's tool folders and sets its
//! cache variables; nobody else can.

use super::build_schema;
use super::repo_less::as_owner;
use crate::db::{now_rfc3339, Db};
use crate::engine::Engine;
use crate::services::repos::settings::Edit;
use crate::services::repos::tool_folders::Asked;
use crate::services::RepoService;
use chrono::Utc;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

/// A workspace with one repository recorded as `host` by its owner, and a
/// member who is not an owner.
struct Fixture {
    engine: Arc<Engine>,
    repo: Uuid,
    owner: Uuid,
    member: Uuid,
    directory: PathBuf,
}

async fn fixture() -> Fixture {
    let directory = env::temp_dir().join(format!("hulahoop-tool-folders-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, member) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'App',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/srv/repo','1',?)")
        .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Amy', 'amy@example.test', ?)",
    )
    .bind(member)
    .bind(now_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(workspace)
    .bind(member)
    .execute(&db.pool)
    .await
    .unwrap();
    let owner = db.local_user_id().await.unwrap();
    RepoService::new(&db)
        .set_by_person(
            repo,
            owner,
            Edit {
                environment: Some("host".into()),
                ..Edit::default()
            },
        )
        .await
        .unwrap();
    Fixture {
        engine: Arc::new(Engine::new(db)),
        repo,
        owner,
        member,
        directory,
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn data(response: async_graphql::Response) -> Value {
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().unwrap()
}

/// A folder some run asked for, still pending: its id.
async fn pending(f: &Fixture) -> Uuid {
    let db = &f.engine.db;
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = now_rfc3339();
    let workspace: Uuid = sqlx::query_scalar("select id from workspaces limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?, ?, 'Developer', 'fake', 'fake', ?, ?)")
        .bind(agent).bind(workspace).bind(&now).bind(&now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) select ?, ?, project_id, id, 'APP-1', 1, 'Task', 'in_progress', ?, ? from repos where id = ?")
        .bind(issue).bind(workspace).bind(&now).bind(&now).bind(f.repo)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?, ?, ?, ?, 1, 'main', 'prompt', '/tmp/none', 'running', 'fake', ?)")
        .bind(run).bind(issue).bind(f.repo).bind(agent).bind(&now)
        .execute(&db.pool).await.unwrap();
    RepoService::new(db)
        .ask_for_folder(
            f.repo,
            Asked {
                path: "/opt/go".into(),
                on_path: vec!["bin".into()],
                why: "the setup runs go".into(),
                run_id: run,
                issue_id: issue,
            },
        )
        .await
        .unwrap();
    RepoService::new(db)
        .tool_folders(f.repo)
        .await
        .unwrap()
        .into_iter()
        .find(|folder| folder.path == "/opt/go")
        .unwrap()
        .id
}

#[tokio::test]
async fn an_owner_adds_decides_and_removes_a_tool_folder() {
    let f = fixture().await;
    let schema = build_schema(f.engine.clone());
    let repo = f.repo;
    let added = data(
        schema
            .execute(as_owner(
                f.owner,
                format!(
                    r#"mutation {{ addToolFolder(repoId: "{repo}", path: "/opt/node", onPath: ["bin"]) {{
                        toolFolders {{ path onPath why state decidedBy }}
                    }} }}"#
                ),
            ))
            .await,
    );
    assert_eq!(
        added["addToolFolder"]["toolFolders"],
        json!([{ "path": "/opt/node", "onPath": ["bin"], "why": "", "state": "approved", "decidedBy": "you" }])
    );

    let id = pending(&f).await;
    let decided = data(
        schema
            .execute(as_owner(
                f.owner,
                format!(
                    r#"mutation {{ decideToolFolder(id: "{id}", approve: false) {{ toolFolders {{ path state askedBy issueKey }} }} }}"#
                ),
            ))
            .await,
    );
    let folders = decided["decideToolFolder"]["toolFolders"]
        .as_array()
        .unwrap();
    let go = folders.iter().find(|f| f["path"] == "/opt/go").unwrap();
    assert_eq!(go["state"], "refused");
    assert_eq!(go["askedBy"], "Developer");
    assert_eq!(go["issueKey"], "APP-1");

    let removed = data(
        schema
            .execute(as_owner(
                f.owner,
                format!(
                    r#"mutation {{ removeToolFolder(id: "{id}") {{ toolFolders {{ path }} }} }}"#
                ),
            ))
            .await,
    );
    assert_eq!(
        removed["removeToolFolder"]["toolFolders"],
        json!([{ "path": "/opt/node" }])
    );
}

#[tokio::test]
async fn a_member_can_change_no_tool_folder_and_no_cache_variable() {
    let f = fixture().await;
    let schema = build_schema(f.engine.clone());
    let (repo, id) = (f.repo, pending(&f).await);
    for mutation in [
        format!(
            r#"mutation {{ addToolFolder(repoId: "{repo}", path: "/opt/x", onPath: ["bin"]) {{ id }} }}"#
        ),
        format!(r#"mutation {{ decideToolFolder(id: "{id}", approve: true) {{ id }} }}"#),
        format!(r#"mutation {{ removeToolFolder(id: "{id}") {{ id }} }}"#),
        format!(
            r#"mutation {{ setRepoSettings(id: "{repo}", cacheVariables: "GOMODCACHE") {{ id }} }}"#
        ),
    ] {
        let refused = schema.execute(as_owner(f.member, mutation.clone())).await;
        assert_eq!(refused.errors.len(), 1, "{mutation}");
    }
    let repos = RepoService::new(&f.engine.db);
    let folders = repos.tool_folders(repo).await.unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].state.to_string(), "pending");
    assert_eq!(repos.get(repo).await.unwrap().cache_variables, "");
}

#[tokio::test]
async fn an_owner_sets_cache_variables_and_is_named_for_them() {
    let f = fixture().await;
    let schema = build_schema(f.engine.clone());
    let repo = f.repo;
    let saved = data(
        schema
            .execute(as_owner(
                f.owner,
                format!(
                    r#"mutation {{ setRepoSettings(id: "{repo}", cacheVariables: "GOMODCACHE\nE2E_CACHE") {{
                        cacheVariables recordings {{ field setBy person }}
                    }} }}"#
                ),
            ))
            .await,
    );
    let row = &saved["setRepoSettings"];
    assert_eq!(row["cacheVariables"], "GOMODCACHE\nE2E_CACHE");
    let recording = row["recordings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["field"] == "cache_variables")
        .unwrap_or_else(|| panic!("no recording of the cache variables: {row}"));
    assert_eq!(recording["setBy"], "person");
    assert_eq!(recording["person"], "you");
}

#[tokio::test]
async fn the_server_says_which_environment_records_tools() {
    let f = fixture().await;
    let schema = build_schema(f.engine.clone());
    let listed = data(
        schema
            .execute(as_owner(
                f.owner,
                "{ environments { name recordsTools } }".to_string(),
            ))
            .await,
    );
    assert_eq!(
        listed["environments"],
        json!([
            { "name": "flake", "recordsTools": false },
            { "name": "host", "recordsTools": true },
        ])
    );
}
