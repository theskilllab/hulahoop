//! `PUT /auth/device`: a device registers itself with its own session, and
//! the session's end forgets it.

use super::*;

#[tokio::test]
async fn a_registered_device_is_in_the_message_until_its_session_ends() {
    let world = world().await;
    let first = world.task("First").await;
    let second = world.task("Second").await;
    world.observe().await;

    world
        .engine
        .move_to(first, IssueStatus::InReview)
        .await
        .unwrap();
    world.observe().await;
    let sends = world.sends();
    assert_eq!(sends.len(), 1, "{sends:?}");
    let devices = &sends[0]["devices"];
    assert_eq!(
        devices,
        &json!([{ "platform": "apple", "token": TOKEN_A, "environment": "sandbox" }])
    );

    world.logout().await;
    assert!(
        world.device_tokens().await.is_empty(),
        "signing out forgets the device"
    );
    let before = world.requests().len();
    world
        .engine
        .move_to(second, IssueStatus::InReview)
        .await
        .unwrap();
    world.observe().await;
    assert_eq!(world.requests().len(), before, "nobody is left to hear it");
}

#[tokio::test]
async fn registering_the_same_token_again_keeps_one_row() {
    let world = world().await;
    assert_eq!(world.put_device(TOKEN_A).await, 204);
    assert_eq!(world.device_tokens().await, [TOKEN_A]);
}

#[tokio::test]
async fn a_bad_body_is_400() {
    let world = world_with(true).await;
    let good = world.device_body(TOKEN_A);
    let mut bad = Vec::new();
    for (field, value) in [
        ("platform", json!("Apple!")),
        ("platform", json!("")),
        ("platform", json!("a".repeat(33))),
        ("token", json!("")),
        ("token", json!("a".repeat(4097))),
        ("environment", json!("staging")),
        ("workspace", json!("not-an-id")),
        ("name", json!("Ada's phone")),
    ] {
        let mut body = good.clone();
        body[field] = value;
        bad.push(body.to_string());
    }
    bad.push("not json".into());
    for body in bad {
        let status = world.put_raw(Some(&world.session), body.clone()).await;
        assert_eq!(status, 400, "{body}");
    }
    assert!(world.device_tokens().await.is_empty());
}

#[tokio::test]
async fn a_bearer_that_is_not_a_members_session_is_403() {
    let world = world_with(true).await;
    let body = world.device_body(TOKEN_A).to_string();
    assert_eq!(world.put_raw(Some(SERVER_TOKEN), body.clone()).await, 403);
    assert_eq!(world.put_raw(None, body.clone()).await, 403);
    assert_eq!(world.put_raw(Some("hs_made_up"), body).await, 403);

    let other = Uuid::now_v7();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?, 'Other', 'other', 'OTH', ?)")
        .bind(other)
        .bind(Utc::now())
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    let mut elsewhere = world.device_body(TOKEN_A);
    elsewhere["workspace"] = json!(other);
    assert_eq!(
        world
            .put_raw(Some(&world.session), elsewhere.to_string())
            .await,
        403
    );
    assert!(world.device_tokens().await.is_empty());
}
