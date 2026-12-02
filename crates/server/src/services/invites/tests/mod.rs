use super::*;
use crate::services::testing::TestDb;

#[tokio::test]
async fn an_invite_is_spent_once_and_grants_its_role() {
    let (db, _) = TestDb::new("invites").await;
    let owner = db.local_user_id().await.unwrap();
    InviteService::new(&db)
        .create("hash", "member", owner, 1_000)
        .await
        .unwrap();

    let mut tx = db.pool.begin().await.unwrap();
    assert_eq!(
        InviteService::spend_in(&mut tx, "wrong", 0).await.unwrap(),
        None
    );
    assert_eq!(
        InviteService::spend_in(&mut tx, "hash", 0)
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );
    assert_eq!(
        InviteService::spend_in(&mut tx, "hash", 0).await.unwrap(),
        None,
        "used"
    );
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn an_expired_invite_grants_nothing_and_a_rolled_back_one_is_still_good() {
    let (db, _) = TestDb::new("invites-expiry").await;
    let owner = db.local_user_id().await.unwrap();
    let invites = InviteService::new(&db);
    invites.create("old", "owner", owner, 1_000).await.unwrap();
    invites
        .create("fresh", "owner", owner, 9_000)
        .await
        .unwrap();

    let mut tx = db.pool.begin().await.unwrap();
    assert_eq!(
        InviteService::spend_in(&mut tx, "old", 1_000)
            .await
            .unwrap(),
        None
    );
    assert!(InviteService::spend_in(&mut tx, "fresh", 1_000)
        .await
        .unwrap()
        .is_some());
    tx.rollback().await.unwrap();

    let mut tx = db.pool.begin().await.unwrap();
    assert_eq!(
        InviteService::spend_in(&mut tx, "fresh", 1_000)
            .await
            .unwrap()
            .as_deref(),
        Some("owner")
    );
    tx.commit().await.unwrap();
}
