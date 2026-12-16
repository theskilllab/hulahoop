//! A remedy's run waits in the queue: until a time (`not_before`), or for
//! the larger memory need its failed run left (`memory_floor_bytes`).

use super::*;

async fn hold_until(world: &World, run: Uuid, not_before: DateTime<Utc>) {
    sqlx::query(
        "update runs set not_before = ?, wait_reason = 'Runs again at a set time' where id = ?",
    )
    .bind(not_before.to_rfc3339())
    .bind(run)
    .execute(&world.engine.db.pool)
    .await
    .unwrap();
}

async fn floor(world: &World, run: Uuid, bytes: u64) {
    sqlx::query("update runs set memory_floor_bytes = ? where id = ?")
        .bind(bytes as i64)
        .bind(run)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

async fn wait_reason(world: &World, run: Uuid) -> Option<String> {
    RunService::new(&world.engine.db)
        .get(run)
        .await
        .unwrap()
        .wait_reason
}

#[tokio::test]
async fn a_held_run_is_not_claimed_before_its_time_and_is_after() {
    let world = world("held").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    hold_until(&world, run.id, Utc::now() + Duration::minutes(2)).await;

    assert_eq!(claimed_with(&world, one_slot()).await, None);
    assert!(
        world.engine.claim_run("old", None).await.unwrap().is_none(),
        "a runner that reports no capacity takes the oldest run, never a held one"
    );
    assert_eq!(
        wait_reason(&world, run.id).await.as_deref(),
        Some("Runs again at a set time"),
        "a held run keeps the reason it waits for"
    );

    hold_until(&world, run.id, Utc::now() - Duration::seconds(1)).await;
    assert_eq!(claimed_with(&world, one_slot()).await, Some(run.id));
}

#[tokio::test]
async fn a_held_run_does_not_stop_a_later_run_from_starting() {
    let world = world("held-later").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    let held = queued_ago(&world, first, 10).await;
    let later = queued(&world, second, world.developer).await;
    hold_until(&world, held.id, Utc::now() + Duration::minutes(10)).await;

    let (claimed, _) = world.engine.claim_run("old", None).await.unwrap().unwrap();
    assert_eq!(claimed.id, later.id);
}

/// First in the line, a run held until later is skipped and holds nothing:
/// the run after it starts.
#[tokio::test]
async fn a_held_run_does_not_hold_the_line() {
    let world = world("held-line").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    let held = queued(&world, first, world.developer).await;
    let later = queued(&world, second, world.developer).await;
    hold_until(&world, held.id, Utc::now() + Duration::minutes(10)).await;

    assert_eq!(claimed_with(&world, one_slot()).await, Some(later.id));
}

#[tokio::test]
async fn a_held_run_keeps_its_reason_when_the_runner_is_full() {
    let world = world("held-full").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    hold_until(&world, run.id, Utc::now() + Duration::minutes(2)).await;
    let full = Capacity {
        running: Some(4),
        ..room(64 * GIB, 500 * GIB, 16.0)
    };

    assert!(world
        .engine
        .claim_run("r1", Some(full))
        .await
        .unwrap()
        .is_none());

    assert_eq!(
        wait_reason(&world, run.id).await.as_deref(),
        Some("Runs again at a set time")
    );
}

#[tokio::test]
async fn a_memory_floor_raises_the_need_the_run_is_admitted_with() {
    let world = world("floor").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    floor(&world, run.id, 6 * GIB).await;

    // Room for the default 3 GB need, not for the floor.
    assert_eq!(claimed_with(&world, one_slot()).await, None);
    let waiting = wait_reason(&world, run.id).await.unwrap_or_default();
    assert!(waiting.starts_with("Needs "), "{waiting}");
    assert!(waiting.ends_with(" GB more memory to start"), "{waiting}");

    let (claimed, need) = world
        .engine
        .claim_run("r1", Some(beside_one(16 * GIB, 500 * GIB, 8.0)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, run.id);
    assert!(need.memory_bytes >= 6 * GIB, "{}", need.memory_bytes);
    assert!(need.floor_bytes >= 6 * GIB, "{}", need.floor_bytes);
}
