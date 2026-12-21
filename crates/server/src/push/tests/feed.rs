//! The loop hears the database's own change feed: nothing calls it by hand.

use super::*;
use std::time::Duration;
use tokio::time;

#[tokio::test]
async fn a_move_reaches_the_relay_through_the_change_feed() {
    let world = world().await;
    let task = world.task("Review me").await;
    tokio::spawn(world.engine.clone().push_loop());
    time::sleep(Duration::from_millis(200)).await;

    world
        .engine
        .move_to(task, IssueStatus::InReview)
        .await
        .unwrap();
    world.engine.db.changes.settled().await;
    for _ in 0..40 {
        if !world.sends().is_empty() {
            break;
        }
        time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(world.sent(), [("review".to_string(), task.to_string())]);
}
