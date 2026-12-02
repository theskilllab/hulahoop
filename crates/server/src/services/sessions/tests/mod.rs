use super::*;
use crate::services::testing::TestDb;
use crate::services::MemberService;

#[tokio::test]
async fn a_session_works_until_it_expires_or_is_ended() {
    let (db, _) = TestDb::new("sessions").await;
    let sessions = SessionService::new(&db);
    let owner = db.local_user_id().await.unwrap();
    sessions.create("hash-a", owner, 1_000).await.unwrap();
    sessions.create("hash-b", owner, 2_000).await.unwrap();

    assert_eq!(sessions.user_of("hash-a", 999).await.unwrap(), Some(owner));
    assert_eq!(
        sessions.user_of("hash-a", 1_000).await.unwrap(),
        None,
        "expired at its end"
    );
    assert_eq!(sessions.user_of("unknown", 0).await.unwrap(), None);

    assert_eq!(sessions.purge_expired(1_500).await.unwrap(), 1);
    assert_eq!(
        sessions.user_of("hash-b", 1_500).await.unwrap(),
        Some(owner)
    );
    sessions.end("hash-b").await.unwrap();
    assert_eq!(sessions.user_of("hash-b", 1_500).await.unwrap(), None);
}

#[tokio::test]
async fn a_session_is_worth_nothing_once_its_owner_is_in_no_workspace() {
    let (db, workspace) = TestDb::new("sessions-left").await;
    let sessions = SessionService::new(&db);
    let members = MemberService::new(&db);
    let owner = db.local_user_id().await.unwrap();

    // A second owner, so the first can leave.
    let other = Uuid::now_v7();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Amy', 'amy@example.test', ?)",
    )
    .bind(other)
    .bind(now_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    members.add_owner(workspace, other).await.unwrap();
    sessions.create("hash", owner, 9_999).await.unwrap();
    assert_eq!(sessions.user_of("hash", 0).await.unwrap(), Some(owner));

    assert!(members.remove(workspace, owner).await.unwrap());
    assert_eq!(sessions.user_of("hash", 0).await.unwrap(), None);

    sessions.create("hash-2", other, 9_999).await.unwrap();
    sessions.end_all_of(other).await.unwrap();
    assert_eq!(sessions.user_of("hash-2", 0).await.unwrap(), None);
}
