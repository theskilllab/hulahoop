use super::*;
use crate::db::now_rfc3339;
use crate::services::testing::TestDb;

/// An empty database with its local workspace.
async fn workspace() -> (TestDb, Uuid) {
    let (db, workspace) = TestDb::new("agents").await;
    (db, workspace)
}

async fn hire(db: &Db, workspace_id: Uuid, name: &str) -> Agent {
    AgentService::new(db)
        .create(NewAgent {
            workspace_id,
            name,
            adapter: "pi",
            model: "model-x",
            connector: None,
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn a_new_agent_is_listed_and_found_by_how_people_write_its_name() {
    let (db, workspace) = workspace().await;
    let agents = AgentService::new(&db);
    let before = agents.list(workspace).await.unwrap().len();
    let author = hire(&db, workspace, "Test Author").await;

    assert_eq!(agents.list(workspace).await.unwrap().len(), before + 1);
    for written in ["Test Author", "test author", "TestAuthor", "TESTAUTHOR"] {
        assert_eq!(
            agents.find_by_name(workspace, written).await.unwrap(),
            Some(author.id),
            "{written}"
        );
    }
    assert_eq!(
        agents.find_by_name(workspace, "Nobody").await.unwrap(),
        None
    );
}

#[tokio::test]
async fn an_update_changes_only_what_it_names() {
    let (db, workspace) = workspace().await;
    let agents = AgentService::new(&db);
    let made = hire(&db, workspace, "Developer").await;

    agents
        .update(
            made.id,
            AgentChanges {
                model: Some("model-y".into()),
                ..AgentChanges::default()
            },
        )
        .await
        .unwrap();
    agents.set_instructions(made.id, "Be brief.").await.unwrap();

    let after = agents.get(made.id).await.unwrap();
    assert_eq!(after.model, "model-y");
    assert_eq!(after.name, "Developer");
    assert_eq!(after.adapter, "pi");
    assert_eq!(after.agents_md, "Be brief.");
}

#[tokio::test]
async fn a_removed_agent_is_gone_and_removing_it_again_says_so() {
    let (db, workspace) = workspace().await;
    let agents = AgentService::new(&db);
    let made = hire(&db, workspace, "Reviewer").await;

    assert!(agents.delete(made.id).await.unwrap());
    assert!(agents.find(made.id).await.unwrap().is_none());
    assert!(agents.get(made.id).await.is_err());
    assert!(!agents.delete(made.id).await.unwrap());
}

#[tokio::test]
async fn any_means_the_agent_that_has_waited_longest() {
    let (db, workspace) = workspace().await;
    let agents = AgentService::new(&db);
    for agent in agents.list(workspace).await.unwrap() {
        agents.delete(agent.id).await.unwrap();
    }
    assert_eq!(agents.least_recently_run(workspace).await.unwrap(), None);

    let zed = hire(&db, workspace, "Zed").await;
    let amy = hire(&db, workspace, "Amy").await;
    // Neither has run: the name decides.
    assert_eq!(
        agents.least_recently_run(workspace).await.unwrap(),
        Some(amy.id)
    );
    let _ = zed;
}

#[tokio::test]
async fn each_adapter_in_use_is_listed_once() {
    let (db, workspace) = workspace().await;
    hire(&db, workspace, "First").await;
    hire(&db, workspace, "Second").await;

    let adapters = AgentService::new(&db).adapters_in_use().await.unwrap();
    assert_eq!(adapters.iter().filter(|a| *a == "pi").count(), 1);
}

/// The service as it is written: the plan's acceptance grep over it.
const SOURCE: &str = include_str!("../../agents.rs");

#[test]
fn no_sqlx_is_left_and_one_raw_statement_says_why() {
    let found: Vec<&str> = SOURCE.lines().filter(|l| l.contains("sqlx")).collect();
    assert!(found.is_empty(), "sqlx is still used: {found:#?}");
    let raw: Vec<&str> = SOURCE
        .lines()
        .filter(|l| l.trim_start().starts_with("// Raw:"))
        .collect();
    assert_eq!(raw.len(), 1, "one raw statement with its reason: {raw:#?}");
    assert!(raw[0].contains("sqlite_master"), "{}", raw[0]);
}

/// A project with one repository, both written as rows.
async fn project_with_repo(db: &Db, workspace_id: Uuid, name: &str) -> (Uuid, Uuid) {
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = now_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,?,?)")
        .bind(project)
        .bind(workspace_id)
        .bind(name)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,?,'/tmp/repo','1',?)")
        .bind(repo)
        .bind(project)
        .bind(name)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    (project, repo)
}

#[tokio::test]
async fn a_second_probe_replaces_the_first_and_forgetting_clears_it() {
    let (db, workspace) = workspace().await;
    let agents = AgentService::new(&db);
    let made = hire(&db, workspace, "Prober").await;
    let (project, repo) = project_with_repo(&db, workspace, "app").await;
    let (other_project, _) = project_with_repo(&db, workspace, "site").await;

    agents
        .record_preflight(made.id, repo, false, "first")
        .await
        .unwrap();
    agents
        .record_preflight(made.id, repo, true, "second")
        .await
        .unwrap();

    let rows: i64 = sqlx::query_scalar("select count(*) from agent_preflight where agent_id = ?")
        .bind(made.id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    assert_eq!(
        agents.preflight(made.id, repo).await.unwrap(),
        Some((1, Some("second".to_string())))
    );
    let in_project = agents.preflights_in_project(project).await.unwrap();
    assert_eq!(in_project.len(), 1);
    assert_eq!(in_project[0].agent_id, made.id);
    assert_eq!(in_project[0].repo_id, repo);
    assert!(in_project[0].ok);
    assert_eq!(in_project[0].detail, "second");
    assert!(agents
        .preflights_in_project(other_project)
        .await
        .unwrap()
        .is_empty());

    agents.forget_preflights(made.id).await.unwrap();
    assert_eq!(agents.preflight(made.id, repo).await.unwrap(), None);
    assert!(agents
        .preflights_in_project(project)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_new_agent_starts_with_empty_instructions() {
    let (db, workspace) = workspace().await;
    let made = hire(&db, workspace, "Fresh").await;
    assert_eq!(made.agents_md, "");
    let stored: String = sqlx::query_scalar("select agents_md from agents where id = ?")
        .bind(made.id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(stored, "");
}

async fn stored_updated_at(db: &Db, id: Uuid) -> String {
    sqlx::query_scalar("select updated_at from agents where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_update_of_two_fields_changes_both_and_an_empty_one_touches_nothing() {
    let (db, workspace) = workspace().await;
    let agents = AgentService::new(&db);
    let made = hire(&db, workspace, "Builder").await;
    let old = "2026-01-01T00:00:00+00:00";
    sqlx::query("update agents set updated_at = ? where id = ?")
        .bind(old)
        .bind(made.id)
        .execute(&db.pool)
        .await
        .unwrap();

    agents
        .update(made.id, AgentChanges::default())
        .await
        .unwrap();
    assert_eq!(stored_updated_at(&db, made.id).await, old);

    agents
        .update(
            made.id,
            AgentChanges {
                name: Some("Maker".into()),
                connector: Some("anthropic".into()),
                ..AgentChanges::default()
            },
        )
        .await
        .unwrap();
    let after = agents.get(made.id).await.unwrap();
    assert_eq!(after.name, "Maker");
    assert_eq!(after.connector.as_deref(), Some("anthropic"));
    assert_eq!(after.adapter, "pi");
    assert_eq!(after.model, "model-x");
    assert_ne!(stored_updated_at(&db, made.id).await, old);
}
