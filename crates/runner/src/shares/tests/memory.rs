//! The memory guard stops a run only when the host is really in trouble,
//! never stops a lone run above the floor, and a run's ceiling follows what
//! the host has available.

use crate::shares::{hard_limit, memory_guard, Groups, Guarded, MemoryGuard, VERY_LOW};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::time::Duration;
use std::{env, fs};
use uuid::Uuid;

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const RESERVE: u64 = 2 * GIB;
const GOING: Guarded = Guarded {
    paused: None,
    stopping: false,
};
const STOPPING: Guarded = Guarded {
    paused: None,
    stopping: true,
};

fn paused(secs: u64) -> Guarded {
    Guarded {
        paused: Some(Duration::from_secs(secs)),
        stopping: false,
    }
}

/// Done when 1: under half the reserve with nothing stalled is short, not
/// out. The run is paused, never stopped.
#[test]
fn low_memory_with_nothing_stalled_stops_no_run() {
    let low = RESERVE / 2 - 1;
    for stalled in [None, Some(0.0), Some(19.9)] {
        assert_eq!(
            memory_guard(low, RESERVE, stalled, &[GOING, GOING]),
            MemoryGuard::Pause(1),
            "stalled {stalled:?}"
        );
        assert_eq!(
            memory_guard(low, RESERVE, stalled, &[GOING, paused(5)]),
            MemoryGuard::Fine,
            "stalled {stalled:?}: one left going, nothing more to do"
        );
    }
}

/// Done when 2: low memory and stalled, the lowest-ranked run is stopped,
/// a paused one before one still going.
#[test]
fn low_memory_and_stalled_stops_the_lowest_ranked_run() {
    let low = RESERVE / 2 - 1;
    assert_eq!(
        memory_guard(low, RESERVE, Some(25.0), &[GOING, GOING]),
        MemoryGuard::Stop(1)
    );
    assert_eq!(
        memory_guard(low, RESERVE, Some(20.0), &[GOING, paused(5), GOING]),
        MemoryGuard::Stop(1)
    );
}

/// Stalling alone, with memory to spare, pauses and never stops.
#[test]
fn stalling_with_memory_to_spare_pauses_and_does_not_stop() {
    assert_eq!(
        memory_guard(8 * GIB, RESERVE, Some(60.0), &[GOING, GOING]),
        MemoryGuard::Pause(1)
    );
    assert_eq!(
        memory_guard(8 * GIB, RESERVE, Some(95.0), &[GOING, paused(5)]),
        MemoryGuard::Fine
    );
}

/// Done when 3: under the very-low floor a run is stopped whatever the
/// stall figure; the only run is stopped as a lone one.
#[test]
fn under_the_floor_a_run_is_stopped_whatever_the_stall() {
    assert_eq!(VERY_LOW, 512 * MIB);
    let floor = VERY_LOW - 1;
    for stalled in [None, Some(0.0), Some(80.0)] {
        assert_eq!(
            memory_guard(floor, RESERVE, stalled, &[GOING, GOING]),
            MemoryGuard::Stop(1),
            "stalled {stalled:?}"
        );
        assert_eq!(
            memory_guard(floor, RESERVE, stalled, &[GOING]),
            MemoryGuard::StopLone(0),
            "stalled {stalled:?}"
        );
        assert_eq!(
            memory_guard(floor, RESERVE, stalled, &[STOPPING, paused(5)]),
            MemoryGuard::StopLone(1),
            "stalled {stalled:?}: a run already stopping is not company"
        );
    }
}

/// Done when 4: a lone run above the floor is not stopped, however low
/// memory is and however stalled the host.
#[test]
fn a_lone_run_above_the_floor_is_not_stopped() {
    for available in [VERY_LOW, RESERVE / 2 - 1, RESERVE - 1] {
        for stalled in [None, Some(25.0), Some(90.0)] {
            assert_eq!(
                memory_guard(available, RESERVE, stalled, &[GOING]),
                MemoryGuard::Fine,
                "{available} bytes, stalled {stalled:?}"
            );
            assert_eq!(
                memory_guard(available, RESERVE, stalled, &[STOPPING, GOING]),
                MemoryGuard::Fine,
                "{available} bytes, stalled {stalled:?}, beside a run stopping"
            );
        }
    }
}

/// A lone run that is paused has nobody to wait for: it goes on at once
/// above the floor, and the ten-minute stop does not apply to it.
#[test]
fn a_lone_paused_run_goes_on_and_is_not_stopped_for_waiting() {
    let low = RESERVE / 2 - 1;
    for waited in [30, 601] {
        assert_eq!(
            memory_guard(low, RESERVE, Some(50.0), &[paused(waited)]),
            MemoryGuard::Resume(0),
            "paused {waited}s"
        );
        assert_eq!(
            memory_guard(low, RESERVE, Some(50.0), &[STOPPING, paused(waited)]),
            MemoryGuard::Resume(1),
            "paused {waited}s beside a run stopping"
        );
    }
    // With company the ten-minute stop is as before.
    assert_eq!(
        memory_guard(RESERVE + 1, RESERVE, None, &[GOING, paused(601)]),
        MemoryGuard::Stop(1)
    );
}

/// A run's ceiling leaves the host a gigabyte of what is available now, and
/// is never more than the old figure nor less than what it holds.
#[test]
fn a_runs_ceiling_follows_what_the_host_has_available() {
    assert_eq!(hard_limit(16 * GIB, 2 * GIB, 9 * GIB, GIB, 0), 9 * GIB);
    // Nothing to spare: the run cannot grow.
    assert_eq!(hard_limit(16 * GIB, 2 * GIB, 512 * MIB, GIB, 0), GIB);
    assert_eq!(hard_limit(16 * GIB, 2 * GIB, GIB, GIB, 0), GIB);
    // More available than the host has for runs: the old figure bounds it.
    assert_eq!(hard_limit(16 * GIB, 2 * GIB, 20 * GIB, GIB, 0), 14 * GIB);
    // Others hold most of it: what it holds and a little, at most.
    let crowded = hard_limit(16 * GIB, 2 * GIB, 9 * GIB, 6 * GIB, 12 * GIB);
    assert!(crowded <= 6 * GIB + 256 * MIB, "{crowded}");
    assert!(crowded >= 6 * GIB, "{crowded}");
}

/// The group files are plain files, so a directory stands in for the
/// kernel's. What a run holds is its memory less the page cache it can give
/// back; shared memory counts as held.
#[test]
fn what_a_run_holds_is_read_from_its_group() {
    let base = env::temp_dir().join(format!("hulahoop-held-{}", Uuid::now_v7()));
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join("cgroup.procs"), "").unwrap();
    let groups = Groups::adopt(&base).unwrap();
    let group = groups.for_run("held").unwrap();
    assert_eq!(group.held(), None, "no files, nothing known");

    let dir = base.join("run-held");
    fs::write(dir.join("memory.current"), "1000000000\n").unwrap();
    fs::write(
        dir.join("memory.stat"),
        "anon 600000000\nfile 300000000\nkernel 10000\nshmem 50000000\nfile_mapped 1000\n",
    )
    .unwrap();
    assert_eq!(
        group.held(),
        Some(1_000_000_000 - (300_000_000 - 50_000_000))
    );
    let _ = fs::remove_dir_all(&base);
}

/// A run is born in its group: the child writes itself into the group
/// between fork and exec, before its first instruction.
#[cfg(target_os = "linux")]
#[test]
fn a_process_spawned_into_a_group_enters_it_before_it_runs() {
    let base = env::temp_dir().join(format!("hulahoop-born-{}", Uuid::now_v7()));
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join("cgroup.procs"), "").unwrap();
    let groups = Groups::adopt(&base).unwrap();
    let group = groups.for_run("born").unwrap();
    let procs = base.join("run-born/cgroup.procs");
    fs::write(&procs, "").unwrap();

    let mut command = Command::new("cat");
    command.arg(&procs);
    group.enter_on_spawn(&mut command);
    let output = command.output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "0");
    let _ = fs::remove_dir_all(&base);
}
