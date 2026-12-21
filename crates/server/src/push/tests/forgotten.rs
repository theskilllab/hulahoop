//! The relay says which tokens are dead; the server forgets those and only those.

use super::*;

#[tokio::test]
async fn a_device_answered_invalid_token_is_forgotten() {
    let world = world().await;
    assert_eq!(world.put_device(TOKEN_B).await, 204);
    {
        let mut relay = world.relay.lock().unwrap();
        relay
            .statuses
            .insert(TOKEN_A.into(), "invalid_token".into());
        relay.statuses.insert(TOKEN_B.into(), "failed".into());
    }
    let task = world.task("Review me").await;
    world.observe().await;
    world
        .engine
        .move_to(task, IssueStatus::InReview)
        .await
        .unwrap();
    world.observe().await;
    assert_eq!(world.sends().len(), 1, "a failed device is not retried");
    assert_eq!(world.device_tokens().await, [TOKEN_B]);
}
