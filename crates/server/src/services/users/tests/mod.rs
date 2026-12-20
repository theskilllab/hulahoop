use super::*;
use crate::services::testing::TestDb;
use hulahoop_entity::users::ActiveModel as UserRow;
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

/// A user written as it is stored, so a test can choose its id and moment.
async fn user(db: &Db, id: Uuid, name: &str, created_at: &str) {
    Users::insert(UserRow {
        id: Set(id),
        name: Set(name.to_string()),
        email: Set(None),
        created_at: Set(created_at.to_string()),
        password_hash: Set(None),
    })
    .exec_without_returning(&db.orm)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_oldest_user_is_the_one_written_first() {
    let db = TestDb::bare("users-oldest").await;
    let (amy, bob) = (Uuid::now_v7(), Uuid::now_v7());
    // Bob's id is the newer one but his row is older: the moment decides.
    user(&db, amy, "Amy", "2026-12-02T00:00:00+00:00").await;
    user(&db, bob, "Bob", "2026-12-01T00:00:00+00:00").await;
    assert_eq!(UserService::new(&db).oldest().await.unwrap(), bob);
}

#[tokio::test]
async fn of_two_users_written_at_one_moment_the_lower_id_is_the_oldest() {
    let db = TestDb::bare("users-oldest-tie").await;
    let (low, high) = (Uuid::now_v7(), Uuid::now_v7());
    assert!(low < high);
    user(&db, high, "High", "2026-12-01T00:00:00+00:00").await;
    user(&db, low, "Low", "2026-12-01T00:00:00+00:00").await;
    assert_eq!(UserService::new(&db).oldest().await.unwrap(), low);
}

#[tokio::test]
async fn a_server_with_no_user_has_no_oldest() {
    let db = TestDb::bare("users-oldest-none").await;
    assert!(UserService::new(&db).oldest().await.is_err());
}
