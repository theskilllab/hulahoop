use super::*;
use std::env;

async fn database() -> Db {
    let directory = env::temp_dir().join(format!("hulahoop-connectors-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    db
}

#[tokio::test]
async fn storing_again_replaces_the_secret_and_gives_the_row_a_new_id() {
    let db = database().await;
    let connectors = ConnectorService::new(&db);
    assert!(connectors
        .find("github", "github_app")
        .await
        .unwrap()
        .is_none());

    connectors
        .store("github", "github_app", "sealed-1", Some("my-app"))
        .await
        .unwrap();
    let first = connectors
        .find("github", "github_app")
        .await
        .unwrap()
        .unwrap();
    connectors
        .store("github", "github_app", "sealed-2", None)
        .await
        .unwrap();
    let second = connectors
        .find("github", "github_app")
        .await
        .unwrap()
        .unwrap();

    assert_eq!(second.secret_ciphertext, "sealed-2");
    assert_eq!(second.label, None);
    assert_ne!(
        first.id, second.id,
        "the old login cannot be handed back over the new"
    );
    assert_eq!(connectors.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_secret_is_swapped_only_for_the_one_that_was_read() {
    let db = database().await;
    let connectors = ConnectorService::new(&db);
    connectors
        .store("pi", "subscription", "old", None)
        .await
        .unwrap();
    let row = connectors
        .find("pi", "subscription")
        .await
        .unwrap()
        .unwrap();

    assert!(!connectors
        .replace_secret(row.id, "something else", "new")
        .await
        .unwrap());
    assert!(connectors
        .replace_secret(row.id, "old", "new")
        .await
        .unwrap());
    assert!(
        !connectors
            .replace_secret(row.id, "old", "newer")
            .await
            .unwrap(),
        "it moved on"
    );
    let after = connectors
        .find("pi", "subscription")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.secret_ciphertext, "new");
}

#[tokio::test]
async fn a_plan_and_a_label_belong_to_a_stored_row_and_go_with_it() {
    let db = database().await;
    let connectors = ConnectorService::new(&db);
    let mut tx = db.pool.begin().await.unwrap();
    assert!(
        !ConnectorService::set_plan_in(&mut tx, "pi", "subscription", Some("pro"))
            .await
            .unwrap(),
        "nothing is stored to take a plan"
    );
    tx.commit().await.unwrap();

    connectors
        .store("pi", "subscription", "sealed", None)
        .await
        .unwrap();
    let mut tx = db.pool.begin().await.unwrap();
    assert!(
        ConnectorService::set_plan_in(&mut tx, "pi", "subscription", Some("pro"))
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    connectors
        .set_label("pi", "subscription", "work")
        .await
        .unwrap();
    let row = connectors
        .find("pi", "subscription")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (row.plan.as_deref(), row.label.as_deref()),
        (Some("pro"), Some("work"))
    );

    connectors.delete("pi", "subscription").await.unwrap();
    assert!(connectors
        .find("pi", "subscription")
        .await
        .unwrap()
        .is_none());
}
