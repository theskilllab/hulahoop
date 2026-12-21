//! With no relay, or nobody to hear it, nothing is read and nothing is sent.

use super::*;

#[tokio::test]
async fn an_empty_relay_address_sends_nothing_and_raises_no_error() {
    let world = world_with(false).await;
    assert_eq!(
        world.put_device(TOKEN_A).await,
        204,
        "a device registers all the same"
    );
    let task = world.task("Review me").await;
    world.observe().await;
    world
        .engine
        .move_to(task, IssueStatus::InReview)
        .await
        .unwrap();
    world.observe().await;
    assert!(world.requests().is_empty());
    assert!(
        world.engine.push.seen.lock().await.is_empty(),
        "no baseline is kept"
    );
}

#[tokio::test]
async fn an_address_and_no_device_send_no_request_at_all() {
    let world = world_with(true).await;
    let task = world.task("Review me").await;
    world.observe().await;
    world
        .engine
        .move_to(task, IssueStatus::InReview)
        .await
        .unwrap();
    world.observe().await;
    assert!(
        world.requests().is_empty(),
        "not even a register: {:?}",
        world.requests()
    );
}
