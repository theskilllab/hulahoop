//! The relay's limits: a `429` pauses sending until it lifts, and a key the
//! relay does not know is replaced once. Neither reaches the person's move.

use super::*;
use crate::services::settings::SettingService;
use chrono::Duration;

fn limit_reached(lifts_at: &str) -> (u16, Value) {
    (
        429,
        json!({ "error": "limit_reached", "lifts_at": lifts_at }),
    )
}

/// Moves the task to review through the engine, as the app does; the move's
/// answer is what it is with no relay at all.
async fn review(world: &World, task: Uuid) {
    let moved = world
        .engine
        .move_to(task, IssueStatus::InReview)
        .await
        .unwrap();
    assert_eq!(moved.status, "in_review");
    world.observe().await;
}

async fn paused_until(world: &World) -> Option<String> {
    SettingService::new(&world.engine.db)
        .get("push_paused_until")
        .await
        .unwrap()
}

#[tokio::test]
async fn after_a_429_on_send_no_event_reaches_the_relay() {
    let world = world().await;
    let tasks = [
        world.task("A").await,
        world.task("B").await,
        world.task("C").await,
    ];
    world.observe().await;
    let lifts_at = (Utc::now() + Duration::hours(6)).to_rfc3339();
    world
        .relay
        .lock()
        .unwrap()
        .send_answers
        .push_back(limit_reached(&lifts_at));

    review(&world, tasks[0]).await;
    let paths: Vec<String> = world.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, ["/v1/register", "/v1/send"]);
    assert_eq!(
        paused_until(&world).await.as_deref(),
        Some(lifts_at.as_str())
    );

    review(&world, tasks[1]).await;
    review(&world, tasks[2]).await;
    assert_eq!(world.requests().len(), 2, "{:?}", world.requests());
}

#[tokio::test]
async fn a_429_on_register_pauses_the_same_way() {
    let world = world().await;
    let tasks = [world.task("A").await, world.task("B").await];
    world.observe().await;
    let lifts_at = (Utc::now() + Duration::hours(6)).to_rfc3339();
    world
        .relay
        .lock()
        .unwrap()
        .register_answers
        .push_back(limit_reached(&lifts_at));

    review(&world, tasks[0]).await;
    review(&world, tasks[1]).await;
    let paths: Vec<String> = world.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, ["/v1/register"]);
    assert!(paused_until(&world).await.is_some());
}

#[tokio::test]
async fn an_unknown_key_registers_again_and_sends_once_more() {
    let world = world().await;
    let task = world.task("A").await;
    world.observe().await;
    let unknown = (401, json!({ "error": "unknown_key" }));
    world.relay.lock().unwrap().send_answers.push_back(unknown);

    review(&world, task).await;
    let requests = world.requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        ["/v1/register", "/v1/send", "/v1/register", "/v1/send"]
    );
    assert_eq!(
        requests[0].body,
        json!({}),
        "register posts an empty object"
    );
    let first_key = requests[1].bearer.clone().unwrap();
    let second_key = requests[3].bearer.clone().unwrap();
    assert_ne!(first_key, second_key, "the second send carries the new key");
    assert_eq!(
        requests[1].body, requests[3].body,
        "the same message is sent again"
    );

    let stored = SettingService::new(&world.engine.db)
        .get("push_relay_key")
        .await
        .unwrap();
    let stored = stored.expect("the key is kept");
    assert!(
        !stored.contains("secret"),
        "the key is sealed, never stored as given"
    );
}
