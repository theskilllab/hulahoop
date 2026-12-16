//! A light turn (predicted at 1 GiB or less) starts past a run that waits
//! for memory and holds the queue, as long as the light turns running at
//! once leave that run its room on an idle runner.

use super::*;
use crate::capacity::light::{cap, is_light, LIGHT_MEMORY};

/// Heavy runs (a Developer run on the repository, 6.0 GB) and light ones (a
/// Developer run on no repository, 0.1 GB), three measured of each.
async fn heavy_and_light(world: &World) {
    for n in 10..13 {
        let issue = task(world, n, true).await;
        measured(
            world,
            issue,
            Some(world.repo),
            world.developer,
            (6_000_000_000, 1.0, 1_000),
        )
        .await;
        let scratch = task(world, n + 10, false).await;
        measured(
            world,
            scratch,
            None,
            world.developer,
            (100_000_000, 0.1, 1_000),
        )
        .await;
    }
}

/// Beside one live run, 3 GiB spare; an idle runner has 8 GiB, so beside a
/// 6.0 GB waiting run two light turns fit.
fn standard() -> Capacity {
    Capacity {
        idle_memory_bytes: Some(8 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..beside_one(3 * GIB, 500 * GIB, 8.0)
    }
}

async fn heavy(world: &World, number: i64, minutes: i64) -> Run {
    let issue = task(world, number, true).await;
    queued_ago(world, issue, minutes).await
}

async fn light(world: &World, number: i64, minutes: i64) -> Run {
    let issue = task(world, number, false).await;
    queued_ago(world, issue, minutes).await
}

async fn wait_of(world: &World, run: Uuid) -> (String, Option<String>) {
    let run = RunService::new(&world.engine.db).get(run).await.unwrap();
    (run.wait_reason.unwrap_or_default(), run.wait_detail)
}

async fn reason_of(world: &World, run: Uuid) -> String {
    wait_of(world, run).await.0
}

fn waits_for_memory(reason: &str) -> bool {
    reason.starts_with("Needs ") && reason.contains(" more memory to start")
}

/// What the claim loop words the waiting run's need from.
async fn need_of(world: &World, run: &Run) -> u64 {
    world.engine.predict_need(run).await.unwrap().memory_bytes
}

/// Done when 1 and 5.
#[tokio::test]
async fn a_light_turn_starts_beside_a_run_that_waits_for_memory() {
    let world = world("light-starts").await;
    heavy_and_light(&world).await;
    let waiting = heavy(&world, 1, 20).await;
    let behind = heavy(&world, 2, 5).await;
    let small = light(&world, 3, 1).await;

    assert_eq!(claimed_with(&world, standard()).await, Some(small.id));
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    let reason = reason_of(&world, behind.id).await;
    assert!(reason.starts_with("Behind KEP-1 in the queue"), "{reason}");

    // The same queue with almost nothing spare: the light turn is let past
    // the hold but does not fit, and says so in its own words.
    let world = self::world("light-does-not-fit").await;
    heavy_and_light(&world).await;
    let waiting = heavy(&world, 1, 20).await;
    let behind = heavy(&world, 2, 5).await;
    let small = light(&world, 3, 1).await;
    let short = Capacity {
        memory_bytes: 50_000_000,
        ..standard()
    };
    assert_eq!(claimed_with(&world, short).await, None);
    let reason = reason_of(&world, small.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    assert!(!reason.contains("Behind"), "{reason}");
    assert!(!reason.contains("kept for"), "{reason}");
    let reason = reason_of(&world, behind.id).await;
    assert!(reason.starts_with("Behind KEP-1 in the queue"), "{reason}");
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
}

/// Done when 2, 3 and 5.
#[tokio::test]
async fn light_turns_start_up_to_the_cap_and_the_waiting_run_goes_when_its_room_is_free() {
    let world = world("light-cap").await;
    heavy_and_light(&world).await;
    let waiting = heavy(&world, 1, 20).await;
    let needs = need_of(&world, &waiting).await;
    let mut lights = Vec::new();
    for (number, minutes) in [(2, 15), (3, 14), (4, 13), (5, 12)] {
        lights.push(light(&world, number, minutes).await);
    }
    // Room for three light turns beside the waiting run on an idle runner.
    let roomy = |running: u32| Capacity {
        running: Some(running),
        max_runs: Some(16),
        idle_memory_bytes: Some(needs + 3 * GIB + GIB / 2),
        ..standard()
    };
    // One heavy run is live; each light turn claimed adds one.
    for (live, expected) in [(1, &lights[0]), (2, &lights[1]), (3, &lights[2])] {
        assert_eq!(
            claimed_with(&world, roomy(live)).await,
            Some(expected.id),
            "light turn {live} of 3 starts"
        );
    }
    assert_eq!(claimed_with(&world, roomy(4)).await, None);
    let (reason, detail) = wait_of(&world, lights[3].id).await;
    assert!(
        reason.starts_with("The room left is kept for KEP-1"),
        "{reason}"
    );
    assert_eq!(detail, None);
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");

    // The heavy live run ends: what is spare now fits the waiting run, which
    // goes before the queued light turn.
    let freed = Capacity {
        memory_bytes: 7 * GIB,
        ..roomy(3)
    };
    assert!(freed.memory_bytes >= needs);
    assert_eq!(claimed_with(&world, freed).await, Some(waiting.id));
    assert_eq!(
        cap(&roomy(1), needs),
        3,
        "the figures above give a cap of 3"
    );
}

/// Done when 3.
#[test]
fn the_cap_is_what_an_idle_runner_leaves_beside_the_waiting_run() {
    let needs = 6_000_000_000;
    let idle = |bytes: Option<u64>| Capacity {
        idle_memory_bytes: bytes,
        ..room(3 * GIB, 500 * GIB, 8.0)
    };
    assert_eq!(LIGHT_MEMORY, GIB);
    assert_eq!(cap(&idle(Some(needs + 3 * GIB + 1)), needs), 3);
    assert_eq!(cap(&idle(Some(needs + GIB)), needs), 1);
    assert_eq!(cap(&idle(Some(needs + GIB - 1)), needs), 0);
    assert_eq!(cap(&idle(Some(needs - 1)), needs), 0);
    assert_eq!(cap(&idle(None), needs), 0);

    assert!(is_light(&need(LIGHT_MEMORY, GIB, 1.0)));
    assert!(!is_light(&need(LIGHT_MEMORY + 1, GIB, 1.0)));
    assert!(!is_light(&default_need(true, false)));
    assert!(!is_light(&default_need(false, false)));
}

/// Done when 3 and 5.
#[tokio::test]
async fn no_light_turn_passes_when_the_cap_is_nought() {
    // An unreported idle room: the heavy run is taken to fit an idle runner
    // and holds the queue, and the cap is 0.
    let world = world("light-no-idle").await;
    heavy_and_light(&world).await;
    let waiting = heavy(&world, 1, 20).await;
    let behind = heavy(&world, 2, 5).await;
    let small = light(&world, 3, 1).await;
    let unreported = Capacity {
        idle_memory_bytes: None,
        ..standard()
    };
    assert_eq!(claimed_with(&world, unreported).await, None);
    let reason = reason_of(&world, small.id).await;
    assert!(
        reason.starts_with("The room left is kept for KEP-1"),
        "{reason}"
    );
    let reason = reason_of(&world, behind.id).await;
    assert!(reason.starts_with("Behind KEP-1 in the queue"), "{reason}");
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");

    // An idle runner with room for one light turn beside the waiting run.
    let world = self::world("light-cap-one").await;
    heavy_and_light(&world).await;
    let waiting = heavy(&world, 1, 20).await;
    let needs = need_of(&world, &waiting).await;
    let first = light(&world, 2, 15).await;
    let second = light(&world, 3, 14).await;
    let one = |running: u32| Capacity {
        running: Some(running),
        idle_memory_bytes: Some(needs + GIB),
        ..standard()
    };
    assert_eq!(claimed_with(&world, one(1)).await, Some(first.id));
    assert_eq!(claimed_with(&world, one(2)).await, None);
    let reason = reason_of(&world, second.id).await;
    assert!(
        reason.starts_with("The room left is kept for KEP-1"),
        "{reason}"
    );
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    assert_eq!(cap(&one(1), needs), 1, "the figures above give a cap of 1");

    // The waiting run needs more than an idle runner has beside one light
    // turn: the cap is 0 and the light turn is kept back.
    let world = self::world("light-cap-short").await;
    heavy_and_light(&world).await;
    let waiting = heavy(&world, 1, 20).await;
    let needs = need_of(&world, &waiting).await;
    let small = light(&world, 2, 15).await;
    let tight = Capacity {
        idle_memory_bytes: Some(needs + GIB - 1),
        ..standard()
    };
    assert_eq!(claimed_with(&world, tight).await, None);
    let reason = reason_of(&world, small.id).await;
    assert!(
        reason.starts_with("The room left is kept for KEP-1"),
        "{reason}"
    );
}

/// Done when 4 and 5. Disk does not come back when a run ends, so nothing
/// passes a run that waits for it.
#[tokio::test]
async fn nothing_passes_a_run_that_waits_for_disk() {
    let world = world("light-disk").await;
    for n in 10..13 {
        let issue = task(&world, n, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (6_000_000_000, 1.0, 10_000_000_000),
        )
        .await;
        let scratch = task(&world, n + 10, false).await;
        measured(
            &world,
            scratch,
            None,
            world.developer,
            (100_000_000, 0.1, 1_000),
        )
        .await;
    }
    let waiting = heavy(&world, 1, 20).await;
    let small = light(&world, 2, 1).await;
    let disk_short = Capacity {
        idle_memory_bytes: Some(64 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..beside_one(64 * GIB, 5 * GIB, 8.0)
    };
    assert_eq!(claimed_with(&world, disk_short).await, None);
    let reason = reason_of(&world, waiting.id).await;
    assert!(
        reason.starts_with("Needs ") && reason.contains(" more disk space to start"),
        "{reason}"
    );
    let reason = reason_of(&world, small.id).await;
    assert!(reason.starts_with("Behind KEP-1 in the queue"), "{reason}");
}

/// Done when 5. A light turn let past the hold that then waits holds
/// nothing back: the heavy run behind it is still behind the first.
#[tokio::test]
async fn a_light_turn_let_through_does_not_hold_the_queue() {
    let world = world("light-no-hold").await;
    heavy_and_light(&world).await;
    let waiting = heavy(&world, 1, 20).await;
    let small = light(&world, 2, 15).await;
    let behind = heavy(&world, 3, 5).await;
    let short = Capacity {
        memory_bytes: 50_000_000,
        ..standard()
    };
    assert_eq!(claimed_with(&world, short).await, None);
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    let reason = reason_of(&world, small.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    let reason = reason_of(&world, behind.id).await;
    assert!(reason.starts_with("Behind KEP-1 in the queue"), "{reason}");
}

/// Done when 5.
#[test]
fn the_kept_for_reason_reads_as_a_sentence() {
    let kept = Reason::KeptFor {
        key: "HUL-1".to_string(),
    };
    assert_eq!(kept.sentence(), "The room left is kept for HUL-1");
    assert_eq!(kept.detail(), None);
    assert_eq!(kept.short(), None);
    let said = kept.said(3);
    assert_eq!(
        said.reason,
        "The room left is kept for HUL-1 · 3rd in the queue"
    );
    assert_eq!(said.detail, None);
}
