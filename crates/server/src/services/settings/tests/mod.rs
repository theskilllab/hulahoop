use super::*;
use crate::services::testing::TestDb;
use sea_orm::TransactionTrait;

#[tokio::test]
async fn a_setting_is_read_back_replaced_and_kept_when_already_set() {
    let (db, _) = TestDb::new("settings").await;
    let settings = SettingService::new(&db);
    assert_eq!(settings.get("colour").await.unwrap(), None);

    settings.set("colour", "blue").await.unwrap();
    settings.set("colour", "green").await.unwrap();
    assert_eq!(
        settings.get("colour").await.unwrap().as_deref(),
        Some("green")
    );

    settings.set_if_absent("colour", "red").await.unwrap();
    settings.set_if_absent("shape", "round").await.unwrap();
    assert_eq!(
        settings.get("colour").await.unwrap().as_deref(),
        Some("green")
    );
    assert_eq!(
        settings.get("shape").await.unwrap().as_deref(),
        Some("round")
    );
}

#[tokio::test]
async fn a_value_can_be_taken_once_and_only_by_who_names_it() {
    let (db, _) = TestDb::new("settings-take").await;
    let settings = SettingService::new(&db);
    settings.set("link", "secret").await.unwrap();

    let tx = db.orm.begin().await.unwrap();
    assert!(!SettingService::take_in(&tx, "link", "a guess")
        .await
        .unwrap());
    assert!(SettingService::take_in(&tx, "link", "secret")
        .await
        .unwrap());
    assert!(!SettingService::take_in(&tx, "link", "secret")
        .await
        .unwrap());
    tx.commit().await.unwrap();
    assert_eq!(settings.get("link").await.unwrap(), None);
}

#[tokio::test]
async fn a_take_that_is_rolled_back_gives_the_value_back() {
    let (db, _) = TestDb::new("settings-rollback").await;
    let settings = SettingService::new(&db);
    settings.set("link", "secret").await.unwrap();
    let tx = db.orm.begin().await.unwrap();
    assert!(SettingService::take_in(&tx, "link", "secret")
        .await
        .unwrap());
    tx.rollback().await.unwrap();
    assert_eq!(
        settings.get("link").await.unwrap().as_deref(),
        Some("secret")
    );
}
