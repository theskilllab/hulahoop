//! A hold for an update and a claim exclude each other, so no run starts
//! between the look at what is active and the hold.

use super::*;
use std::{env, fs};
use tokio::time::timeout;

#[tokio::test]
async fn a_hold_waits_for_a_claim_in_progress() {
    let directory = env::temp_dir().join(format!("hulahoop-hold-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    let engine = Engine::new(db);

    let claim = engine.claiming().await.expect("nothing holds the queue");
    let waited = timeout(Duration::from_millis(100), engine.hold_for_update()).await;
    assert!(waited.is_err(), "the hold was given while a claim was open");

    drop(claim);
    let status = timeout(Duration::from_secs(5), engine.hold_for_update())
        .await
        .expect("the hold is given once the claim ends")
        .unwrap();
    assert!(status.held);
    assert!(status.active.is_empty());
    assert!(
        engine.claiming().await.is_none(),
        "a claim after the hold gets nothing"
    );
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_released_hold_lets_claims_through() {
    let directory = env::temp_dir().join(format!("hulahoop-release-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    let engine = Engine::new(db);

    assert!(engine.hold_for_update().await.unwrap().held);
    assert!(engine.update_status().await.unwrap().held);
    engine.release_update_hold().await.unwrap();

    assert!(!engine.update_status().await.unwrap().held);
    assert!(engine.claiming().await.is_some());
    let _ = fs::remove_dir_all(directory);
}
