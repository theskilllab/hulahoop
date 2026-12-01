use super::*;

/// An empty database with its local workspace.
async fn workspace() -> (Db, Uuid) {
    let directory = std::env::temp_dir().join(format!("hulahoop-milestones-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    (db, workspace)
}

#[tokio::test]
async fn a_new_milestone_is_open_and_listed_oldest_first() {
    let (db, workspace) = workspace().await;
    let first = create(
        &db,
        workspace,
        None,
        "  Beta  ".into(),
        "notes".into(),
        None,
    )
    .await
    .unwrap();
    let second = create(
        &db,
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
    let ids: Vec<Uuid> = list(&db, workspace)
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
    let refused = create(&db, workspace, None, " ab ".into(), String::new(), None)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("needs a title"), "{refused}");
    assert!(list(&db, workspace).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_update_changes_only_what_it_names() {
    let (db, workspace) = workspace().await;
    let made = create(
        &db,
        workspace,
        None,
        "Beta".into(),
        "notes".into(),
        Some("2027-01-31".into()),
    )
    .await
    .unwrap();

    let closed = update(&db, made.id, None, None, Some("closed".into()), None)
        .await
        .unwrap();
    assert_eq!(closed.status, "closed");
    assert_eq!(closed.title, "Beta");
    assert_eq!(closed.body, "notes");
    assert_eq!(closed.target_date.as_deref(), Some("2027-01-31"));

    let refused = update(&db, made.id, None, None, Some("paused".into()), None)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("open or closed"), "{refused}");
    assert_eq!(get(&db, made.id).await.unwrap().status, "closed");
}

#[tokio::test]
async fn a_missing_milestone_is_none_to_find_and_an_error_to_get() {
    let (db, _) = workspace().await;
    let nobody = Uuid::now_v7();
    assert!(find(&db, nobody).await.unwrap().is_none());
    let error = get(&db, nobody).await.unwrap_err();
    assert!(error.to_string().contains("not found"), "{error}");
}
