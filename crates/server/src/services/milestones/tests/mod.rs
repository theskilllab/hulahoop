use super::*;
use std::env;

/// An empty database with its local workspace.
async fn workspace() -> (Db, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-milestones-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    (db, workspace)
}

#[tokio::test]
async fn a_new_milestone_is_open_and_listed_oldest_first() {
    let (db, workspace) = workspace().await;
    let first = MilestoneService::new(&db)
        .create(workspace, None, "  Beta  ".into(), "notes".into(), None)
        .await
        .unwrap();
    let second = MilestoneService::new(&db)
        .create(
            workspace,
            None,
            "Launch".into(),
            String::new(),
            Some("2027-01-31".into()),
        )
        .await
        .unwrap();

    assert_eq!(first.title, "Beta", "the title is trimmed");
    assert_eq!(first.status, "open");
    assert_eq!(second.target_date.as_deref(), Some("2027-01-31"));
    let ids: Vec<Uuid> = MilestoneService::new(&db)
        .list(workspace)
        .await
        .unwrap()
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, [first.id, second.id]);
}

#[tokio::test]
async fn a_title_too_short_to_refer_to_is_refused() {
    let (db, workspace) = workspace().await;
    let refused = MilestoneService::new(&db)
        .create(workspace, None, " ab ".into(), String::new(), None)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("needs a title"), "{refused}");
    assert!(MilestoneService::new(&db)
        .list(workspace)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn an_update_changes_only_what_it_names() {
    let (db, workspace) = workspace().await;
    let made = MilestoneService::new(&db)
        .create(
            workspace,
            None,
            "Beta".into(),
            "notes".into(),
            Some("2027-01-31".into()),
        )
        .await
        .unwrap();

    let closed = MilestoneService::new(&db)
        .update(made.id, None, None, Some("closed".into()), None)
        .await
        .unwrap();
    assert_eq!(closed.status, "closed");
    assert_eq!(closed.title, "Beta");
    assert_eq!(closed.body, "notes");
    assert_eq!(closed.target_date.as_deref(), Some("2027-01-31"));

    let refused = MilestoneService::new(&db)
        .update(made.id, None, None, Some("paused".into()), None)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("open or closed"), "{refused}");
    assert_eq!(
        MilestoneService::new(&db)
            .get(made.id)
            .await
            .unwrap()
            .status,
        "closed"
    );
}

#[tokio::test]
async fn a_missing_milestone_is_none_to_find_and_an_error_to_get() {
    let (db, _) = workspace().await;
    let nobody = Uuid::now_v7();
    assert!(MilestoneService::new(&db)
        .find(nobody)
        .await
        .unwrap()
        .is_none());
    let error = MilestoneService::new(&db).get(nobody).await.unwrap_err();
    assert!(error.to_string().contains("not found"), "{error}");
}
