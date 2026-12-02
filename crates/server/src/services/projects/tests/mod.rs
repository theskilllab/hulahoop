use super::*;
use std::env;

/// An empty database with its local workspace.
async fn workspace() -> (Db, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-projects-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    (db, workspace)
}

async fn make(db: &Db, workspace_id: Uuid, name: &str, prefix: &str, color: &str) -> Project {
    let id = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id,
            workspace_id,
            name,
            prefix,
            color,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    ProjectService::new(db).get(id).await.unwrap()
}

#[tokio::test]
async fn a_project_is_found_by_id_prefix_and_name() {
    let (db, workspace) = workspace().await;
    let projects = ProjectService::new(&db);
    let bali = make(&db, workspace, "Bali", "BAL", PROJECT_COLORS[0]).await;

    assert_eq!(projects.find(bali.id).await.unwrap().unwrap().name, "Bali");
    assert_eq!(
        projects
            .find_by_prefix(workspace, "BAL")
            .await
            .unwrap()
            .map(|p| p.id),
        Some(bali.id)
    );
    assert_eq!(
        projects
            .find_by_name(workspace, "Bali")
            .await
            .unwrap()
            .map(|p| p.id),
        Some(bali.id)
    );
    assert!(projects
        .find_by_prefix(workspace, "ATL")
        .await
        .unwrap()
        .is_none());
    assert!(projects.get(Uuid::now_v7()).await.is_err());
    assert!(projects
        .list(workspace)
        .await
        .unwrap()
        .iter()
        .any(|p| p.id == bali.id));
}

#[tokio::test]
async fn a_project_dropped_with_its_transaction_was_never_created() {
    let (db, workspace) = workspace().await;
    let id = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id,
            workspace_id: workspace,
            name: "Gone",
            prefix: "GON",
            color: PROJECT_COLORS[0],
        },
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    assert!(ProjectService::new(&db).find(id).await.unwrap().is_none());
}

#[tokio::test]
async fn a_new_project_takes_a_colour_nobody_wears() {
    let (db, workspace) = workspace().await;
    let projects = ProjectService::new(&db);
    let first = projects.next_color(workspace).await.unwrap();
    make(&db, workspace, "One", "ONE", first).await;
    let second = projects.next_color(workspace).await.unwrap();
    assert_ne!(first, second);
}

#[tokio::test]
async fn a_name_and_a_colour_are_checked_before_they_are_stored() {
    let (db, workspace) = workspace().await;
    let projects = ProjectService::new(&db);
    let made = make(&db, workspace, "Bali", "BAL", PROJECT_COLORS[0]).await;

    assert!(projects.rename(made.id, " x ").await.is_err());
    assert!(projects
        .update(made.id, None, Some("#123456"))
        .await
        .is_err());
    let after = projects
        .update(made.id, Some("  Atlas "), Some(PROJECT_COLORS[1]))
        .await
        .unwrap();
    assert_eq!(after.name, "Atlas");
    assert_eq!(after.color, PROJECT_COLORS[1]);
    assert_eq!(
        after.prefix.as_deref(),
        Some("BAL"),
        "the prefix is untouched"
    );
}
