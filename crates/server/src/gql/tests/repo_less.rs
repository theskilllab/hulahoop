use super::build_schema;
use crate::auth::CurrentUser;
use crate::db::Db;
use crate::engine::Engine;
use crate::services::MilestoneService;
use chrono::Utc;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

/// A request made by the local owner, as the transport would make it.
pub(super) fn as_owner(owner: Uuid, query: String) -> async_graphql::Request {
    async_graphql::Request::new(query).data(CurrentUser { id: owner })
}

async fn run(schema: &super::HulahoopSchema, owner: Uuid, query: String) -> serde_json::Value {
    let response = schema.execute(as_owner(owner, query)).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().unwrap()
}

/// A task filed with no project has no repository; one filed under a
/// project takes that project's repository; moving a task between the two
/// takes or drops the repository with it.
#[tokio::test]
async fn the_repository_follows_the_project() {
    let directory = env::temp_dir().join(format!("hulahoop-gql-{}", Uuid::now_v7()));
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
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let schema = build_schema(Arc::new(Engine::new(db)));

    let loose = run(
            &schema,
            owner,
            format!(r#"mutation {{ createIssue(workspaceId: "{workspace}", title: "Research", body: "") {{ id repoId projectId }} }}"#),
        )
        .await;
    assert!(loose["createIssue"]["repoId"].is_null());
    assert!(loose["createIssue"]["projectId"].is_null());

    let filed = run(
            &schema,
            owner,
            format!(r#"mutation {{ createIssue(projectId: "{project}", title: "Button", body: "") {{ id repoId }} }}"#),
        )
        .await;
    assert_eq!(filed["createIssue"]["repoId"], repo.to_string());

    let id = loose["createIssue"]["id"].as_str().unwrap().to_string();
    let moved = run(
            &schema,
            owner,
            format!(r#"mutation {{ updateIssue(id: "{id}", projectId: "{project}") {{ repoId projectId }} }}"#),
        )
        .await;
    assert_eq!(moved["updateIssue"]["repoId"], repo.to_string());
    assert_eq!(moved["updateIssue"]["projectId"], project.to_string());

    let cleared = run(
        &schema,
        owner,
        format!(
            r#"mutation {{ updateIssue(id: "{id}", projectId: null) {{ repoId projectId }} }}"#
        ),
    )
    .await;
    assert!(cleared["updateIssue"]["repoId"].is_null());
    assert!(cleared["updateIssue"]["projectId"].is_null());

    let untouched = run(
        &schema,
        owner,
        format!(
            r#"mutation {{ updateIssue(id: "{id}", title: "Research, again") {{ repoId title }} }}"#
        ),
    )
    .await;
    assert!(untouched["updateIssue"]["repoId"].is_null());

    let _ = fs::remove_dir_all(directory);
}

/// The New task sheet can file a task under a milestone, but only one of
/// the task's own workspace.
#[tokio::test]
async fn a_new_task_can_start_in_a_milestone_of_its_workspace() {
    let directory = env::temp_dir().join(format!("hulahoop-gql-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let engine = Arc::new(Engine::new(db));
    let ours = MilestoneService::new(&engine.db)
        .create(workspace, None, "Beta".into(), String::new(), None)
        .await
        .unwrap();
    let other = engine
        .create_workspace("Elsewhere", Some("ELS"), None)
        .await
        .unwrap();
    let theirs = MilestoneService::new(&engine.db)
        .create(other.id, None, "Launch".into(), String::new(), None)
        .await
        .unwrap();
    let schema = build_schema(engine);

    let filed = run(
            &schema,
            owner,
            format!(
                r#"mutation {{ createIssue(workspaceId: "{workspace}", title: "Docs", body: "", milestoneId: "{}") {{ milestoneId }} }}"#,
                ours.id
            ),
        )
        .await;
    assert_eq!(filed["createIssue"]["milestoneId"], ours.id.to_string());

    let loose = run(
            &schema,
            owner,
            format!(r#"mutation {{ createIssue(workspaceId: "{workspace}", title: "Notes", body: "") {{ milestoneId }} }}"#),
        )
        .await;
    assert!(loose["createIssue"]["milestoneId"].is_null());

    let refused = schema
            .execute(as_owner(owner, format!(
                r#"mutation {{ createIssue(workspaceId: "{workspace}", title: "Leak", body: "", milestoneId: "{}") {{ id }} }}"#,
                theirs.id
            )))
            .await;
    assert_eq!(refused.errors.len(), 1);
    assert!(refused.errors[0].message.contains("another workspace"));

    let _ = fs::remove_dir_all(directory);
}
