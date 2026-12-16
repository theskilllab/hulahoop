//! A runner that speaks rooms starts every run light, on
//! [`LIGHT_MEMORY`], and grants the build room a run asks for in the
//! queue's order, on a later claim.

use super::*;
use crate::api::room::heartbeat_room;
use crate::capacity::light::{cap, LIGHT_MEMORY};
use crate::capacity::rooms::Claimed;
use crate::mcp::room_tools::{ask, wait_for_room};
use serde_json::{json, Value};

const NEXT: &str =
    "Call ask_for_build_room again now, and do nothing else until it answers granted.";

/// Three measured runs on the repository at 5 GiB, and three repo-less runs
/// at 2 GiB, all by the developer.
async fn history(world: &World) {
    for n in 10..13 {
        let issue = task(world, n, true).await;
        let big = (5 * GIB) as i64;
        measured(
            world,
            issue,
            Some(world.repo),
            world.developer,
            (big, 1.0, 1_000),
        )
        .await;
        let scratch = task(world, n + 10, false).await;
        let small = (2 * GIB) as i64;
        measured(world, scratch, None, world.developer, (small, 1.0, 1_000)).await;
    }
}

/// A run queued now on a task on the repository, predicted at 5 GiB.
async fn big(world: &World, number: i64) -> Run {
    let issue = task(world, number, true).await;
    queued(world, issue, world.developer).await
}

/// A run queued now on a repo-less task, predicted at 2 GiB.
async fn small(world: &World, number: i64) -> Run {
    let issue = task(world, number, false).await;
    queued(world, issue, world.developer).await
}

/// A runner with one run given room and `live` runs in all, and `free`
/// bytes of memory left.
fn host(free: u64, live: u32) -> Capacity {
    Capacity {
        running: Some(live),
        heavy: Some(1),
        max_runs: Some(16),
        idle_memory_bytes: Some(16 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..room(free, 500 * GIB, 8.0)
    }
}

async fn claim(world: &World, capacity: Capacity) -> Option<Claimed> {
    world
        .engine
        .claim("r1", Some(capacity), true)
        .await
        .unwrap()
}

fn what(claimed: &Option<Claimed>) -> String {
    match claimed {
        None => "nothing".to_string(),
        Some(Claimed::Run(run, _)) => format!("run {}", run.id),
        Some(Claimed::Room { run_id, .. }) => format!("room for {run_id}"),
    }
}

fn started(claimed: Option<Claimed>) -> (Run, Need) {
    match claimed {
        Some(Claimed::Run(run, need)) => (run, need),
        other => panic!("expected a run to start, got {}", what(&other)),
    }
}

fn granted(claimed: Option<Claimed>) -> (Uuid, Need) {
    match claimed {
        Some(Claimed::Room { run_id, need }) => (run_id, need),
        other => panic!("expected a grant, got {}", what(&other)),
    }
}

async fn reread(world: &World, run: Uuid) -> Run {
    RunService::new(&world.engine.db).get(run).await.unwrap()
}

async fn reason_of(world: &World, run: Uuid) -> String {
    reread(world, run).await.wait_reason.unwrap_or_default()
}

fn waits_to_build(reason: &str) -> bool {
    reason.starts_with("Needs ") && reason.contains(" more memory to build")
}

/// `run` is claimed light beside `live - 1` other runs, then asks for room.
async fn asking(world: &World, run: &Run, live: u32) {
    let (claimed, _) = started(claim(world, host(GIB + GIB / 2, live)).await);
    assert_eq!(claimed.id, run.id);
    RunService::new(&world.engine.db)
        .ask_room(run.id)
        .await
        .unwrap();
}

/// Done when 1.
#[tokio::test]
async fn a_run_too_big_for_the_room_left_starts_light_at_once() {
    let world = world("rooms-light-start").await;
    history(&world).await;
    let run = big(&world, 1).await;
    assert_eq!(
        world.engine.predict_need(&run).await.unwrap().memory_bytes,
        5 * GIB
    );

    let (claimed, need) = started(claim(&world, host(GIB + GIB / 2, 1)).await);
    assert_eq!(claimed.id, run.id);
    assert_eq!(need.memory_bytes, LIGHT_MEMORY);
    assert!(need.light);
    assert!(need.rank.is_some(), "the claim carries the run's rank");
    assert_eq!(need.max_cores, None);
    assert_eq!(serde_json::to_value(need).unwrap()["light"], json!(true));
    let run = reread(&world, run.id).await;
    assert_eq!(run.status, "running");
    assert_eq!(run.allowance_bytes, Some(LIGHT_MEMORY as i64));
    assert_eq!(run.room_asked_at, None);
}

/// Done when 2.
#[tokio::test]
async fn a_light_run_that_never_asks_finishes_without_waiting() {
    let world = world("rooms-never-asks").await;
    history(&world).await;
    let run = big(&world, 1).await;
    started(claim(&world, host(GIB + GIB / 2, 1)).await);
    // A claim with no room at all: a run that did not ask is no request.
    assert!(claim(&world, host(0, 2)).await.is_none());
    let read = reread(&world, run.id).await;
    assert_eq!(read.wait_reason, None);
    assert!(!read.waits_for_room());

    let completion: RunCompletion =
        serde_json::from_value(json!({ "status": "succeeded" })).unwrap();
    world.engine.complete_run(run.id, completion).await.unwrap();
    let read = reread(&world, run.id).await;
    assert_eq!(read.room_asked_at, None);
    assert_eq!(read.room_granted_at, None);
    assert_eq!(read.wait_reason, None);
    assert_eq!(read.wait_detail, None);
}

/// Done when 3.
#[tokio::test]
async fn a_request_waits_on_its_run_and_is_granted_on_a_later_claim() {
    let world = world("rooms-grant").await;
    history(&world).await;
    let run = big(&world, 1).await;
    asking(&world, &run, 2).await;

    // 1.5 GiB free and the run's own 1 GiB: 2.5 GiB short of 5 GiB.
    assert!(claim(&world, host(GIB + GIB / 2, 2)).await.is_none());
    let read = reread(&world, run.id).await;
    assert_eq!(read.status, "running");
    assert!(read.room_asked_at.is_some());
    assert!(read.waits_for_room());
    let reason = read.wait_reason.unwrap_or_default();
    assert!(waits_to_build(&reason), "{reason}");

    let hold = StdDuration::from_secs(30);
    let (answer, claimed) = tokio::join!(wait_for_room(&world.engine, run.id, hold), async {
        time::sleep(StdDuration::from_millis(300)).await;
        claim(&world, host(6 * GIB, 2)).await
    });
    let (run_id, need) = granted(claimed);
    assert_eq!(run_id, run.id);
    assert!(!need.light);
    assert!(need.rank.is_some());
    let answer = answer.unwrap();
    assert_eq!(answer["room"], json!("granted"), "{answer}");
    assert_eq!(answer["memory_bytes"], json!(need.memory_bytes), "{answer}");

    let read = reread(&world, run.id).await;
    assert!(read.room_granted_at.is_some());
    assert_eq!(read.room_memory_bytes, Some(need.memory_bytes as i64));
    assert_eq!(read.wait_reason, None);
    assert_eq!(read.wait_detail, None);
    assert!(!read.waits_for_room());
    let runs: i64 = sqlx::query_scalar("select count(*) from runs where issue_id = ?")
        .bind(run.issue_id)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(runs, 1, "a grant creates no run");
}

/// Done when 4.
#[tokio::test]
async fn an_earlier_request_is_granted_before_a_later_one_that_would_fit() {
    let world = world("rooms-order").await;
    history(&world).await;
    let first = big(&world, 1).await;
    asking(&world, &first, 2).await;
    let second = small(&world, 2).await;
    asking(&world, &second, 3).await;

    // 2 GiB free: with its own 1 GiB the 2 GiB request would fit, but the
    // 5 GiB request entered the line first.
    assert!(claim(&world, host(2 * GIB, 3)).await.is_none());
    let reason = reason_of(&world, first.id).await;
    assert!(waits_to_build(&reason), "{reason}");
    let reason = reason_of(&world, second.id).await;
    assert!(reason.starts_with("Behind KEP-1 in the queue"), "{reason}");
    assert!(reread(&world, second.id).await.waits_for_room());

    let (run_id, _) = granted(claim(&world, host(5 * GIB, 3)).await);
    assert_eq!(run_id, first.id, "the earlier request goes first");
    let (run_id, _) = granted(claim(&world, host(2 * GIB, 3)).await);
    assert_eq!(run_id, second.id);
}

/// Done when 5.
#[tokio::test]
async fn behind_a_request_queued_runs_start_up_to_the_cap() {
    let world = world("rooms-cap").await;
    history(&world).await;
    let holder = big(&world, 1).await;
    asking(&world, &holder, 2).await;
    let needs = world
        .engine
        .predict_need(&holder)
        .await
        .unwrap()
        .memory_bytes;
    let mut queue = Vec::new();
    for number in 2..5 {
        queue.push(big(&world, number).await);
    }
    // 3 GiB free and its own 1 GiB do not fit the 5 GiB request; an idle
    // runner leaves room for two light runs beside it.
    let beside = |live: u32| Capacity {
        idle_memory_bytes: Some(needs + 2 * GIB + GIB / 2),
        ..host(3 * GIB, live)
    };
    assert_eq!(cap(&beside(2), needs), 2, "the figures give a cap of 2");
    for (live, expected) in [(2, &queue[0]), (3, &queue[1])] {
        let (run, need) = started(claim(&world, beside(live)).await);
        assert_eq!(run.id, expected.id);
        assert_eq!(need.memory_bytes, LIGHT_MEMORY);
    }
    assert!(claim(&world, beside(4)).await.is_none());
    let reason = reason_of(&world, queue[2].id).await;
    assert!(
        reason.starts_with("The room left is kept for KEP-1"),
        "{reason}"
    );
    assert_eq!(reread(&world, queue[2].id).await.status, "queued");
    let reason = reason_of(&world, holder.id).await;
    assert!(waits_to_build(&reason), "{reason}");
}

/// Done when 6.
#[tokio::test]
async fn with_every_slot_taken_a_request_is_granted_and_nothing_starts() {
    let world = world("rooms-full").await;
    history(&world).await;
    let run = big(&world, 1).await;
    asking(&world, &run, 2).await;
    let queued = big(&world, 2).await;
    let full = Capacity {
        max_runs: Some(2),
        ..host(8 * GIB, 2)
    };

    let (run_id, _) = granted(claim(&world, full).await);
    assert_eq!(run_id, run.id);
    let again = claim(&world, full).await;
    assert!(again.is_none(), "{}", what(&again));
    let read = reread(&world, queued.id).await;
    assert_eq!(read.status, "queued");
    let reason = read.wait_reason.unwrap_or_default();
    assert!(reason.starts_with("All 2 run slots are in use"), "{reason}");
}

/// Done when 7.
#[tokio::test]
async fn a_claim_without_rooms_is_served_as_before_and_its_run_has_room() {
    let world = world("rooms-off").await;
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let claimed = world
        .engine
        .claim("r1", Some(one_slot()), false)
        .await
        .unwrap();
    let (claimed, need) = started(claimed);
    assert_eq!(claimed.id, run.id);
    assert_eq!(need.basis, "defaults");
    assert_eq!(need.memory_bytes, 3 * GIB, "the whole need, as before");
    assert!(!need.light);
    assert_eq!(serde_json::to_value(need).unwrap().get("light"), None);
    let read = reread(&world, run.id).await;
    assert_eq!(read.allowance_bytes, None);

    let answer = time::timeout(StdDuration::from_secs(5), ask(&world.engine, &read))
        .await
        .expect("answered at once")
        .unwrap();
    assert_eq!(answer["room"], json!("granted"), "{answer}");
    assert_eq!(answer.get("next"), None);
}

/// Done when 8.
#[tokio::test]
async fn the_tool_answers_waiting_with_the_reason_after_its_hold() {
    let world = world("rooms-hold").await;
    history(&world).await;
    let run = big(&world, 1).await;
    asking(&world, &run, 2).await;
    assert!(claim(&world, host(GIB + GIB / 2, 2)).await.is_none());
    let reason = reason_of(&world, run.id).await;
    assert!(waits_to_build(&reason), "{reason}");

    let hold = StdDuration::from_millis(400);
    let began = time::Instant::now();
    let answer: Value = wait_for_room(&world.engine, run.id, hold).await.unwrap();
    assert!(began.elapsed() >= hold, "it held for its whole hold");
    assert!(
        began.elapsed() < StdDuration::from_secs(5),
        "and not much more"
    );
    assert_eq!(answer["room"], json!("waiting"), "{answer}");
    assert_eq!(answer["reason"], json!(reason), "{answer}");
    assert_eq!(answer["next"], json!(NEXT), "{answer}");
    let read = reread(&world, run.id).await;
    assert_eq!(read.status, "running");
    assert!(read.waits_for_room(), "the request keeps its place");
}

/// Done when 9.
#[tokio::test]
async fn memory_is_predicted_from_the_runs_given_room() {
    let world = world("rooms-history").await;
    // Five runs that only read and three given room to build. The median
    // of all eight is 130; of those given room, 5 GB.
    for (n, memory) in [(10, 100), (11, 110), (12, 120), (13, 130), (14, 140)] {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (memory, 0.5, 10),
        )
        .await;
    }
    for (n, memory) in [
        (20, 4_000_000_000),
        (21, 5_000_000_000),
        (22, 6_000_000_000),
    ] {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (memory, 0.5, 10),
        )
        .await;
        sqlx::query("update runs set allowance_bytes = ?, room_granted_at = ?, room_memory_bytes = ? where issue_id = ?")
            .bind(LIGHT_MEMORY as i64)
            .bind(db::now_rfc3339())
            .bind(memory)
            .bind(issue)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
    }
    let issue = task(&world, 1, true).await;
    let run = queued(&world, issue, world.developer).await;
    let need = world.engine.predict_need(&run).await.unwrap();
    assert_eq!(need.memory_bytes, 5_000_000_000);
    assert_eq!(need.basis, "repository and agent");
}

/// Done when 10.
#[tokio::test]
async fn the_heartbeat_says_waiting_then_granted() {
    let world = world("rooms-heartbeat").await;
    history(&world).await;
    let run = big(&world, 1).await;
    started(claim(&world, host(GIB + GIB / 2, 1)).await);
    let beat = heartbeat_room(&world.engine, run.id).await.unwrap();
    assert_eq!(beat, None, "a run that has not asked says nothing of room");

    RunService::new(&world.engine.db)
        .ask_room(run.id)
        .await
        .unwrap();
    let beat = heartbeat_room(&world.engine, run.id).await.unwrap();
    assert_eq!(beat, Some(json!({ "state": "waiting" })));
    assert!(claim(&world, host(GIB + GIB / 2, 1)).await.is_none());
    let beat = heartbeat_room(&world.engine, run.id).await.unwrap();
    assert_eq!(beat, Some(json!({ "state": "waiting" })));

    let (_, need) = granted(claim(&world, host(6 * GIB, 1)).await);
    let beat = heartbeat_room(&world.engine, run.id).await.unwrap();
    assert_eq!(
        beat,
        Some(json!({ "state": "granted", "need": { "memoryBytes": need.memory_bytes } }))
    );
}
