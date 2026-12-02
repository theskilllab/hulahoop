use super::*;
use crate::services::testing::TestDb;

fn token<'a>(sealed: &'a str, login: &'a str) -> NewPersonalToken<'a> {
    NewPersonalToken {
        secret_ciphertext: sealed,
        login,
        name: Some("Amy"),
        avatar_url: None,
        token_hint: "ghp_…abcd",
        problems: "[]",
        validated_at: "2026-12-01T10:00:00+00:00",
    }
}

#[tokio::test]
async fn a_person_has_one_token_per_provider_and_can_forget_it() {
    let (db, _) = TestDb::new("personal-tokens").await;
    let tokens = PersonalTokenService::new(&db);
    let owner = db.local_user_id().await.unwrap();
    assert!(tokens.find(owner, "github").await.unwrap().is_none());

    tokens
        .store(owner, "github", token("sealed-1", "amy"))
        .await
        .unwrap();
    tokens
        .store(owner, "github", token("sealed-2", "amy-renamed"))
        .await
        .unwrap();
    let stored = tokens.find(owner, "github").await.unwrap().unwrap();
    assert_eq!(
        stored.secret_ciphertext, "sealed-2",
        "the newer one replaced it"
    );
    assert_eq!(stored.login, "amy-renamed");
    assert_eq!(stored.name.as_deref(), Some("Amy"));
    assert!(tokens.find(owner, "gitlab").await.unwrap().is_none());

    assert!(tokens.delete(owner, "github").await.unwrap());
    assert!(!tokens.delete(owner, "github").await.unwrap());
    assert!(tokens.find(owner, "github").await.unwrap().is_none());
}
