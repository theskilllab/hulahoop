use super::*;
use std::{env, fs, process};

#[test]
fn one_run_has_every_core_and_more_runs_split_them_evenly() {
    let cores: Vec<usize> = (0..8).collect();
    assert_eq!(core_shares(&cores, &[None]), vec![cores.clone()]);
    assert_eq!(
        core_shares(&cores, &[None; 2]),
        vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
    );
    assert_eq!(
        core_shares(&cores, &[None; 3]),
        vec![vec![0, 1, 2], vec![3, 4, 5], vec![6, 7]]
    );
    assert!(core_shares(&cores, &[]).is_empty());
}

/// A run the server limited keeps to its limit, and what it leaves goes
/// to the runs that may still take more.
#[test]
fn a_limited_run_leaves_its_spare_cores_to_the_others() {
    let cores: Vec<usize> = (0..8).collect();
    // Alone and limited: the rest of the cores stay idle.
    assert_eq!(core_shares(&cores, &[Some(5)]), vec![vec![0, 1, 2, 3, 4]]);
    // A limit above the even share changes nothing.
    assert_eq!(
        core_shares(&cores, &[Some(5), None]),
        vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
    );
    // Under it, the other run takes what is left.
    assert_eq!(
        core_shares(&cores, &[Some(2), None]),
        vec![vec![0, 1], vec![2, 3, 4, 5, 6, 7]]
    );
    // The spare goes to the oldest run that may take it, up to its limit.
    assert_eq!(
        core_shares(&cores, &[Some(1), Some(4), Some(2)]),
        vec![vec![0], vec![1, 2, 3, 4], vec![5, 6]]
    );
    // A limit of nothing is still a core.
    assert_eq!(core_shares(&cores, &[Some(0)]), vec![vec![0]]);
}

/// The runner may itself be confined: its cores are what is shared.
#[test]
fn the_shares_come_out_of_the_cores_the_runner_has() {
    assert_eq!(
        core_shares(&[2, 3, 6, 7], &[None; 2]),
        vec![vec![2, 3], vec![6, 7]]
    );
}

#[test]
fn more_runs_than_cores_still_get_a_core_each() {
    assert_eq!(
        core_shares(&[0, 1], &[None; 3]),
        vec![vec![0], vec![1], vec![0]]
    );
    assert_eq!(core_shares(&[], &[None; 2]), vec![Vec::<usize>::new(); 2]);
}

/// A child confined to one core sees one core, and so does what it starts.
#[cfg(target_os = "linux")]
#[test]
fn a_confined_process_and_its_children_see_only_their_share() {
    use std::process::{Command, Stdio};
    let cores = own_cores();
    let mut child = Command::new("sh")
        .args(["-c", "read go; nproc"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    confine(&[child.id() as i64], &cores[..1]);
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1");
}

#[test]
fn pressure_and_swap_are_read_from_what_the_kernel_prints() {
    let text = "some avg10=31.20 avg60=4.00 avg300=1.00 total=1\nfull avg10=22.50 avg60=3.00 avg300=0.50 total=1\n";
    assert_eq!(parse_pressure(text), Some(22.5));
    assert_eq!(parse_pressure("nothing"), None);
    assert_eq!(
        parse_swap_total("MemTotal: 10 kB\nSwapTotal:       2048 kB\n"),
        Some(2048 * 1024)
    );
    assert_eq!(parse_swap_total("SwapTotal: 0 kB"), Some(0));
}

const GIB: u64 = 1 << 30;
const GOING: Guarded = Guarded {
    paused: None,
    stopping: false,
};
fn paused(secs: u64) -> Guarded {
    Guarded {
        paused: Some(Duration::from_secs(secs)),
        stopping: false,
    }
}

#[test]
fn a_host_with_room_is_left_alone() {
    assert_eq!(
        memory_guard(8 * GIB, 2 * GIB, Some(0.0), &[GOING, GOING]),
        MemoryGuard::Fine
    );
    assert_eq!(memory_guard(0, 2 * GIB, None, &[]), MemoryGuard::Fine);
}

/// Short: the newest run still going is paused, then the next newest,
/// never the last one going.
#[test]
fn a_short_host_pauses_the_newest_run_and_keeps_one_going() {
    let reserve = 2 * GIB;
    assert_eq!(
        memory_guard(reserve - 1, reserve, None, &[GOING, GOING, GOING]),
        MemoryGuard::Pause(2)
    );
    assert_eq!(
        memory_guard(reserve - 1, reserve, None, &[GOING, GOING, paused(5)]),
        MemoryGuard::Pause(1)
    );
    assert_eq!(
        memory_guard(reserve - 1, reserve, None, &[GOING, paused(9), paused(5)]),
        MemoryGuard::Fine
    );
    assert_eq!(
        memory_guard(reserve - 1, reserve, None, &[GOING]),
        MemoryGuard::Fine
    );
    // Stalled for memory counts as short whatever is said to be available.
    assert_eq!(
        memory_guard(8 * GIB, reserve, Some(25.0), &[GOING, GOING]),
        MemoryGuard::Pause(1)
    );
}

/// Nearly out (low memory and stalled): pausing has not been enough, so
/// the newest run is stopped, a paused one before one still going.
#[test]
fn a_host_nearly_out_stops_the_newest_run_paused_ones_first() {
    let reserve = 2 * GIB;
    let out = reserve / 2 - 1;
    let stalled = Some(25.0);
    assert_eq!(
        memory_guard(out, reserve, stalled, &[GOING, paused(5), GOING]),
        MemoryGuard::Stop(1)
    );
    assert_eq!(
        memory_guard(out, reserve, stalled, &[GOING, GOING]),
        MemoryGuard::Stop(1)
    );
    // One already asked to stop is not asked again; the next one is.
    let stopping = Guarded {
        paused: None,
        stopping: true,
    };
    assert_eq!(
        memory_guard(out, reserve, stalled, &[GOING, GOING, stopping]),
        MemoryGuard::Stop(1)
    );
}

#[test]
fn a_paused_run_goes_on_when_there_is_room_and_is_stopped_when_there_never_is() {
    let reserve = 2 * GIB;
    // Barely out of the reserve is not room yet: it would be paused again.
    assert_eq!(
        memory_guard(reserve + 1, reserve, None, &[GOING, paused(30)]),
        MemoryGuard::Fine
    );
    assert_eq!(
        memory_guard(3 * GIB, reserve, None, &[GOING, paused(30), paused(10)]),
        MemoryGuard::Resume(1)
    );
    assert_eq!(
        memory_guard(reserve + 1, reserve, None, &[GOING, paused(601)]),
        MemoryGuard::Stop(1)
    );
}

#[test]
fn a_runs_limits_are_what_the_others_leave_and_an_even_share() {
    // 16 GiB, 2 kept for the host: alone a run may take the other 14.
    // With the host's memory to spare, as the old rule had it.
    assert_eq!(hard_limit(16 * GIB, 2 * GIB, 16 * GIB, GIB, 0), 14 * GIB);
    assert_eq!(
        hard_limit(16 * GIB, 2 * GIB, 16 * GIB, GIB, 5 * GIB),
        9 * GIB
    );
    // Never under what it holds already.
    assert_eq!(
        hard_limit(16 * GIB, 2 * GIB, 16 * GIB, 6 * GIB, 12 * GIB),
        6 * GIB + (256 << 20)
    );
    assert_eq!(soft_limit(16 * GIB, 2 * GIB, 1), 14 * GIB);
    assert_eq!(soft_limit(16 * GIB, 2 * GIB, 2), 7 * GIB);
    assert_eq!(soft_limit(6 * GIB, 2 * GIB, 3), 4 * GIB / 3);
}

/// The group files are plain files, so a directory stands in for the
/// kernel's: what is written is what the kernel would have been told.
#[test]
fn a_runs_group_is_made_limited_read_and_removed() {
    let base = env::temp_dir().join(format!("hulahoop-groups-{}", process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("run-stale")).unwrap();
    fs::write(base.join("cgroup.procs"), "11\n12\n").unwrap();
    let groups = Groups::adopt(&base).unwrap();
    // The service's own processes moved to a leaf, the last one written.
    assert_eq!(
        fs::read_to_string(base.join("main/cgroup.procs")).unwrap(),
        "12"
    );
    assert_eq!(
        fs::read_to_string(base.join("cgroup.subtree_control")).unwrap(),
        "+memory +cpu"
    );
    // What a killed runner left is killed. The kernel's group would then
    // be removed; a plain directory keeps the file that was written.
    assert_eq!(
        fs::read_to_string(base.join("run-stale/cgroup.kill")).unwrap(),
        "1"
    );

    assert!(groups.for_run("../..").is_none());
    let group = groups.for_run("0193-ab/../cd").unwrap();
    assert!(base.join("run-0193-abcd").is_dir());
    group.add(77);
    assert_eq!(group.pids(), vec![77]);
    group.limit(9 * GIB, Some(4 * GIB));
    let read = |name: &str| fs::read_to_string(base.join("run-0193-abcd").join(name));
    assert_eq!(read("memory.max").unwrap(), (9 * GIB).to_string());
    assert_eq!(read("memory.high").unwrap(), (4 * GIB).to_string());
    group.limit(9 * GIB, None);
    assert_eq!(read("memory.high").unwrap(), "max");
    assert_eq!(group.oom_kills(), 0);
    fs::write(
        base.join("run-0193-abcd/memory.events"),
        "low 0\nhigh 4\nmax 9\noom 2\noom_kill 2\n",
    )
    .unwrap();
    assert_eq!(group.oom_kills(), 2);
    let _ = fs::remove_dir_all(&base);
}

fn rank(tier: u8, queued_ms: i64) -> Rank {
    Rank {
        due_day: u32::MAX,
        priority: 2,
        queued_ms,
        tier,
        family: 1,
    }
}

/// Done when 8: the order the runner puts its live runs in is best
/// ranked first, whichever started first; ties keep the given order.
#[test]
fn runs_are_ordered_best_ranked_first_and_ties_keep_their_order() {
    use crate::resources::Rank;
    // The piece that entered the line first goes first, whatever the
    // tier; inside one place, the tier.
    let ranks = [rank(0, 3), rank(2, 1), rank(1, 2)];
    assert_eq!(rank_order(&ranks), vec![1, 2, 0]);
    assert_eq!(rank_order(&[rank(2, 5), rank(0, 5)]), vec![1, 0]);
    // The earlier milestone date, then priority, then the place.
    let dated = |due_day, priority, queued_ms| Rank {
        due_day,
        priority,
        queued_ms,
        tier: 1,
        family: 1,
    };
    let ranks = [
        dated(u32::MAX, 0, 1),
        dated(20_000, 3, 2),
        dated(19_000, 3, 3),
        dated(19_000, 1, 4),
    ];
    assert_eq!(rank_order(&ranks), vec![3, 2, 1, 0]);
    assert_eq!(
        rank_order(&[Rank::UNRANKED, Rank::UNRANKED, Rank::UNRANKED]),
        vec![0, 1, 2]
    );
    assert!(rank_order(&[]).is_empty());
}

/// Done when 8: with the host short of memory, the run last in the line
/// is paused and then stopped even when it started first and is further
/// along.
#[test]
fn the_lower_ranked_run_gives_way_whichever_started_first() {
    let reserve = 2 * GIB;
    // Live runs, oldest first: an In review run of a piece that entered
    // the line later, then a To do run of the piece that entered first.
    let ranks = [rank(0, 2), rank(2, 1)];
    let order = rank_order(&ranks);
    let guarded = vec![GOING; order.len()];
    let live = |guard: MemoryGuard| match guard {
        MemoryGuard::Pause(i) => MemoryGuard::Pause(order[i]),
        MemoryGuard::Stop(i) => MemoryGuard::Stop(order[i]),
        other => other,
    };
    assert_eq!(
        live(memory_guard(reserve - 1, reserve, None, &guarded)),
        MemoryGuard::Pause(0),
        "the later piece's run is paused, not the first piece's"
    );
    assert_eq!(
        live(memory_guard(reserve / 2 - 1, reserve, Some(25.0), &guarded)),
        MemoryGuard::Stop(0)
    );
    // Once that run is paused it is still the one stopped.
    let paused_first = [GOING, paused(5)];
    assert_eq!(
        live(memory_guard(
            reserve / 2 - 1,
            reserve,
            Some(25.0),
            &paused_first
        )),
        MemoryGuard::Stop(0)
    );
    // Places swapped: the other run gives way.
    let ranks = [rank(2, 1), rank(0, 2)];
    let order = rank_order(&ranks);
    assert_eq!(order, vec![0, 1]);
    assert_eq!(
        memory_guard(reserve - 1, reserve, None, &guarded),
        MemoryGuard::Pause(1)
    );
}

/// The larger share of cores goes to the better-ranked run.
#[test]
fn the_better_ranked_run_gets_the_larger_share_of_cores() {
    let cores = [0, 1, 2];
    let ranks = [rank(0, 2), rank(2, 1)];
    let order = rank_order(&ranks);
    let limits = vec![None; order.len()];
    let shares = core_shares(&cores, &limits);
    // Shares come out in rank order: index 0 is the best-ranked run.
    assert_eq!(order[0], 1);
    assert_eq!(shares[0].len(), 2);
    assert_eq!(shares[1].len(), 1);
}
