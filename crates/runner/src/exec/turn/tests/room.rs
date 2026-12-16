//! Time spent waiting for build room is not running time, and a light run
//! that holds more than its allowance is over only when it does so on two
//! samples in a row, or when the kernel killed in its group.

use crate::exec::turn::room::{out_of_time, over_allowance};
use hulahoop_core::{StopKind, ROOM_WAIT_MINUTES};
use std::time::Duration;

fn minutes(count: u64) -> Duration {
    Duration::from_secs(count * 60)
}

#[test]
fn a_run_inside_its_wall_clock_goes_on() {
    assert_eq!(out_of_time(minutes(10), Duration::ZERO, minutes(120)), None);
}

#[test]
fn a_run_past_its_wall_clock_is_out_of_time() {
    assert_eq!(
        out_of_time(minutes(121), Duration::ZERO, minutes(120)),
        Some(StopKind::Timeout)
    );
}

#[test]
fn waiting_for_room_is_not_counted_toward_the_wall_clock() {
    // 130 minutes since it started, 20 of them waiting: 110 of running.
    assert_eq!(out_of_time(minutes(130), minutes(20), minutes(120)), None);
    // Past the wall clock even when the waiting is taken off.
    assert_eq!(
        out_of_time(minutes(150), minutes(20), minutes(120)),
        Some(StopKind::Timeout)
    );
}

#[test]
fn a_run_past_its_wall_clock_only_because_it_waited_goes_on() {
    let wait = minutes(ROOM_WAIT_MINUTES as u64);
    assert_eq!(out_of_time(wait, wait, minutes(120)), None);
}

#[test]
fn four_hours_of_waiting_stops_the_run_as_room_wait() {
    let waited = minutes(ROOM_WAIT_MINUTES as u64) + Duration::from_secs(1);
    assert_eq!(
        out_of_time(minutes(300), waited, minutes(120)),
        Some(StopKind::RoomWait)
    );
    // The waiting rule is read first, even when the run is past its wall
    // clock too.
    assert_eq!(
        out_of_time(minutes(600), waited, minutes(120)),
        Some(StopKind::RoomWait)
    );
}

#[test]
fn one_sample_over_the_allowance_is_not_enough() {
    let mut strikes = 0;
    assert!(!over_allowance(2_000, 1_000, 0, &mut strikes));
    assert!(over_allowance(2_000, 1_000, 0, &mut strikes));
}

#[test]
fn a_sample_inside_the_allowance_starts_the_count_again() {
    let mut strikes = 0;
    assert!(!over_allowance(2_000, 1_000, 0, &mut strikes));
    assert!(!over_allowance(1_000, 1_000, 0, &mut strikes));
    assert_eq!(strikes, 0);
    assert!(!over_allowance(2_000, 1_000, 0, &mut strikes));
    assert!(over_allowance(2_000, 1_000, 0, &mut strikes));
}

#[test]
fn a_kernel_kill_in_the_runs_group_is_over_at_once() {
    let mut strikes = 0;
    assert!(over_allowance(500, 1_000, 1, &mut strikes));
}

#[test]
fn a_run_inside_its_allowance_is_never_over() {
    let mut strikes = 0;
    for _ in 0..5 {
        assert!(!over_allowance(999, 1_000, 0, &mut strikes));
    }
}
