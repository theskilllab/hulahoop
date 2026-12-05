use super::*;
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
