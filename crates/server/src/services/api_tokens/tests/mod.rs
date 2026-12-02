use super::*;
use crate::services::testing::TestDb;

#[tokio::test]
async fn a_token_signs_in_until_its_owner_revokes_it() {
    let (db, _) = TestDb::new("api-tokens").await;
    let tokens = ApiTokenService::new(&db);
    let owner = db.local_user_id().await.unwrap();
    let id = tokens.create(owner, "laptop", "hash").await.unwrap();

    assert_eq!(tokens.user_of("hash").await.unwrap(), Some(owner));
    assert_eq!(tokens.user_of("another hash").await.unwrap(), None);
    let listed = tokens.list(owner).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].id, listed[0].name.as_str()), (id, "laptop"));

    let stranger = Uuid::now_v7();
    assert!(
        !tokens.revoke(id, stranger).await.unwrap(),
        "only its owner revokes it"
    );
    assert_eq!(tokens.user_of("hash").await.unwrap(), Some(owner));
    assert!(tokens.revoke(id, owner).await.unwrap());
    assert!(!tokens.revoke(id, owner).await.unwrap(), "already revoked");
    assert_eq!(tokens.user_of("hash").await.unwrap(), None);
    assert!(tokens.list(owner).await.unwrap().is_empty());
}

#[tokio::test]
async fn every_token_of_a_person_can_be_revoked_at_once() {
    let (db, _) = TestDb::new("api-tokens-all").await;
    let tokens = ApiTokenService::new(&db);
    let owner = db.local_user_id().await.unwrap();
    tokens.create(owner, "one", "hash-1").await.unwrap();
    tokens.create(owner, "two", "hash-2").await.unwrap();

    tokens.revoke_all_of(owner).await.unwrap();
    assert_eq!(tokens.user_of("hash-1").await.unwrap(), None);
    assert_eq!(tokens.user_of("hash-2").await.unwrap(), None);
}
