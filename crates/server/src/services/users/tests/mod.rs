use super::*;
use crate::services::testing::TestDb;
use sea_orm::TransactionTrait;

#[tokio::test]
async fn a_server_waits_for_its_owner_until_someone_has_a_password() {
    let (db, _) = TestDb::new("users-setup").await;
    let users = UserService::new(&db);
    let first = db.local_user_id().await.unwrap();
    assert!(!users.any_with_password().await.unwrap());

    let tx = db.orm.begin().await.unwrap();
    UserService::set_profile_in(&tx, first, "Amy", "amy@example.test", "hashed")
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(users.any_with_password().await.unwrap());
    let shown = users.find(first).await.unwrap().unwrap();
    assert_eq!(
        (shown.name.as_str(), shown.email.as_deref()),
        ("Amy", Some("amy@example.test"))
    );
    let account = users.login("amy@example.test").await.unwrap().unwrap();
    assert_eq!(
        (account.id, account.password_hash.as_deref()),
        (first, Some("hashed"))
    );
}

#[tokio::test]
async fn an_email_belongs_to_one_account() {
    let (db, _) = TestDb::new("users-email").await;
    let tx = db.orm.begin().await.unwrap();
    let amy = UserService::create_in(&tx, "Amy", "amy@example.test", "hashed")
        .await
        .unwrap();
    let again = UserService::create_in(&tx, "Imposter", "amy@example.test", "other")
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(amy.is_some());
    assert_eq!(again, None, "a taken email is reported, not an error");
    let users = UserService::new(&db);
    assert_eq!(
        users.login("amy@example.test").await.unwrap().unwrap().id,
        amy.unwrap()
    );
    assert!(users.login("nobody@example.test").await.unwrap().is_none());
    assert!(users.find(Uuid::now_v7()).await.unwrap().is_none());
}
