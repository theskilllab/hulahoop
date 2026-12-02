use super::*;
use std::env;

/// An empty database, which starts with its one local workspace.
async fn server() -> (Db, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-workspaces-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let local = db.seed_local().await.unwrap();
    (db, local)
}

#[tokio::test]
async fn the_oldest_workspace_is_the_one_people_join() {
    let (db, local) = server().await;
    let workspaces = WorkspaceService::new(&db);
    let bali = workspaces.create("Bali", "BAL").await.unwrap();

    assert_eq!(workspaces.primary().await.unwrap(), local);
    let ids: Vec<Uuid> = workspaces
        .list()
        .await
        .unwrap()
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(ids, [local, bali.id]);
    assert_eq!(bali.default_prefix, "BAL");
    assert!(workspaces.get(Uuid::now_v7()).await.is_err());
}

#[tokio::test]
async fn two_workspaces_with_one_name_get_slugs_of_their_own() {
    let (db, _) = server().await;
    let workspaces = WorkspaceService::new(&db);
    let first = workspaces.create("Team Bali!", "BAL").await.unwrap();
    let second = workspaces.create("Team Bali!", "BA2").await.unwrap();
    assert_eq!(first.slug, "team-bali");
    assert_eq!(second.slug, "team-bali-2");
    assert_eq!(workspaces.free_slug("???").await.unwrap(), "workspace");
}

#[tokio::test]
async fn a_rename_and_lumis_model_are_stored() {
    let (db, local) = server().await;
    let workspaces = WorkspaceService::new(&db);
    workspaces.rename(local, "Home", "HOM").await.unwrap();
    let after = workspaces
        .set_lumi(local, "pi", "provider/model")
        .await
        .unwrap();
    assert_eq!(after.name, "Home");
    assert_eq!(after.default_prefix, "HOM");
    assert_eq!(after.lumi_harness.as_deref(), Some("pi"));
    assert_eq!(after.lumi_model.as_deref(), Some("provider/model"));
}

#[tokio::test]
async fn ids_can_be_read_inside_a_transaction() {
    let (db, local) = server().await;
    let mut tx = db.pool.begin().await.unwrap();
    assert_eq!(WorkspaceService::ids_in(&mut tx).await.unwrap(), [local]);
}
