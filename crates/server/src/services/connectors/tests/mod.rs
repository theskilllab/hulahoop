use super::*;
use crate::services::testing::TestDb;
use sea_orm::TransactionTrait;

async fn database() -> TestDb {
    let (db, _) = TestDb::new("connectors").await;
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
        .store("opencode_go", "api_key", "old", None)
        .await
        .unwrap();
    let row = connectors
        .find("opencode_go", "api_key")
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
        .find("opencode_go", "api_key")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.secret_ciphertext, "new");
}

#[tokio::test]
async fn a_plan_and_a_label_belong_to_a_stored_row_and_go_with_it() {
    let db = database().await;
    let connectors = ConnectorService::new(&db);
    let tx = db.orm.begin().await.unwrap();
    assert!(
        !ConnectorService::set_plan_in(&tx, "opencode_go", "api_key", Some("pro"))
            .await
            .unwrap(),
        "nothing is stored to take a plan"
    );
    tx.commit().await.unwrap();

    connectors
        .store("opencode_go", "api_key", "sealed", None)
        .await
        .unwrap();
    let tx = db.orm.begin().await.unwrap();
    assert!(
        ConnectorService::set_plan_in(&tx, "opencode_go", "api_key", Some("pro"))
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    connectors
        .set_label("opencode_go", "api_key", "work")
        .await
        .unwrap();
    let row = connectors
        .find("opencode_go", "api_key")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (row.plan.as_deref(), row.label.as_deref()),
        (Some("pro"), Some("work"))
    );

    connectors.delete("opencode_go", "api_key").await.unwrap();
    assert!(connectors
        .find("opencode_go", "api_key")
        .await
        .unwrap()
        .is_none());
}

mod pi_login_removed;
