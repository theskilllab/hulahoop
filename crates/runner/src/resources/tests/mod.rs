use super::*;
#[cfg(target_os = "linux")]
use crate::resources::grandchild;
#[cfg(target_os = "linux")]
use crate::shares::Groups;
#[cfg(target_os = "linux")]
use std::thread;
use std::time::Duration;
use std::{env, fs};

fn member(pid: i64, ppid: i64, pgrp: i64, rss: u64) -> ProcessUse {
    ProcessUse {
        pid,
        start: pid as u64 * 10,
        ppid,
        pgrp,
        rss_bytes: rss,
        own_cpu_secs: 0.0,
        children_cpu_secs: 0.0,
    }
}

/// A harness starts each command in a group of its own. The compilers
/// below it are the run's all the same, and a stranger's are not.
#[test]
fn a_run_is_everything_its_agent_started_whatever_group_it_is_in() {
    let all = [
        member(100, 50, 100, 1),   // the agent, leading its group
        member(101, 100, 100, 2),  // a helper in the agent's group
        member(200, 100, 200, 4),  // a shell the agent started in a new group
        member(201, 200, 200, 8),  // cargo below it
        member(202, 201, 200, 16), // rustc below that
        member(300, 50, 300, 32),  // another run's agent
        member(301, 300, 301, 64), // and its build
    ];
    let tree = tree_of(&all, 100, &HashSet::new());
    let pids: Vec<i64> = tree.iter().map(|p| p.pid).collect();
    assert_eq!(pids, vec![100, 101, 200, 201, 202]);
    assert_eq!(tree.iter().map(|p| p.rss_bytes).sum::<u64>(), 31);
    // The agent's group alone, which is what was measured before.
    let group: u64 = all
        .iter()
        .filter(|p| p.pgrp == 100)
        .map(|p| p.rss_bytes)
        .sum();
    assert_eq!(group, 3);
}

/// A child is found whatever order the process table lists it in.
#[test]
fn a_child_listed_before_its_parent_is_still_found() {
    let all = [
        member(202, 201, 200, 16),
        member(201, 200, 200, 8),
        member(200, 100, 200, 4),
        member(100, 50, 100, 1),
    ];
    assert_eq!(tree_of(&all, 100, &HashSet::new()).len(), 4);
}

/// The shell that started a build exits and the build is handed to init:
/// nothing links it to the agent any more, but an earlier sample saw it.
#[test]
fn a_process_seen_before_stays_the_runs_after_its_parent_exits() {
    let orphan = member(202, 1, 200, 16);
    let child = member(203, 202, 200, 32);
    let all = [member(100, 50, 100, 1), orphan, child];
    assert_eq!(tree_of(&all, 100, &HashSet::new()).len(), 1);
    let known = HashSet::from([(202, orphan.start)]);
    let tree = tree_of(&all, 100, &known);
    assert_eq!(tree.iter().map(|p| p.rss_bytes).sum::<u64>(), 49);
    // The pid handed out again to something else is not the run's.
    let reused = HashSet::from([(202, 1)]);
    assert_eq!(tree_of(&all, 100, &reused).len(), 1);
}

/// Init adopts strangers; being its child makes nothing part of a run.
#[test]
fn a_run_led_by_nothing_holds_nothing() {
    let all = [member(1, 0, 1, 1), member(7, 1, 7, 2)];
    assert!(tree_of(&all, 0, &HashSet::new()).is_empty());
    let known = HashSet::from([(1, 10)]);
    assert_eq!(tree_of(&all, 100, &known).len(), 1);
}

/// The meter remembers the run's processes and their groups between
/// samples, and says its measures cover the whole tree.
#[test]
fn the_meter_keeps_the_groups_it_saw_and_reports_the_scope() {
    let meter = Meter::new(Need::DEFAULT);
    meter.observe(
        &[member(100, 50, 100, 5), member(200, 100, 200, 7)],
        Instant::now(),
    );
    assert_eq!(meter.groups(), vec![100, 200]);
    assert_eq!(meter.rss(), 12);
    let report = meter.report();
    assert_eq!(report["peakMemoryBytes"], 12);
    assert_eq!(report["resourceScope"], SCOPE_TREE);
}

/// A pause stops what the agent started and leaves the agent itself
/// running; a resume lets it go on. Read from the kernel's process table.
#[cfg(target_os = "linux")]
#[test]
fn a_pause_stops_the_builds_and_not_the_agent() {
    use std::os::unix::process::CommandExt;
    let state = |pid: i64| -> Option<String> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        Some(stat[stat.rfind(')')? + 2..].split(' ').next()?.to_string())
    };
    let mut command = Command::new("sleep");
    command.arg("30").process_group(0);
    grandchild::in_own_session(&mut command, "exec sleep 30");
    let mut agent = command.spawn().unwrap();
    let pgid = agent.id() as i64;
    let meter = Meter::new(Need::DEFAULT);
    meter.agent_is(pgid);
    let mut build = None;
    for _ in 0..100 {
        meter.sample(pgid);
        build = meter.groups().into_iter().find(|group| *group != pgid);
        if build.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let build = build.expect("the build's group was never seen");
    let wait_for = |pid: i64, want: &str| {
        for _ in 0..100 {
            if state(pid).as_deref() == Some(want) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    };
    meter.pause();
    let stopped = wait_for(build, "T");
    let agent_state = state(pgid);
    let paused_for = meter.paused_for();
    meter.resume();
    let going = wait_for(build, "S");
    for group in [pgid, build] {
        let _ = Command::new("kill")
            .args(["-9", &format!("-{group}")])
            .status();
    }
    let _ = agent.wait();
    assert!(stopped, "the build was not paused");
    assert_ne!(
        agent_state.as_deref(),
        Some("T"),
        "the agent was paused too"
    );
    assert!(paused_for.is_some());
    assert!(going, "the build did not go on");
    assert!(meter.paused_for().is_none());
}

/// Against the kernel's own control groups, which a test run does not
/// have: `systemd-run --user --scope -p Delegate=yes` gives it some.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a delegated control group"]
fn a_run_in_a_real_group_is_limited_and_killed_alone() {
    use std::os::unix::process::CommandExt;
    let own = fs::read_to_string("/proc/self/cgroup").unwrap();
    let path = own
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .unwrap();
    let base = Path::new("/sys/fs/cgroup").join(path.trim_start_matches('/'));
    let groups = Groups::adopt(&base).unwrap();
    // This test moved to the leaf with everything else in the scope.
    let now = fs::read_to_string("/proc/self/cgroup").unwrap();
    assert!(now.trim_end().ends_with("/main"), "{now}");

    let meter = Meter::new(Need::DEFAULT);
    meter.join(groups.for_run("test-run").unwrap());
    // A child that fills memory in a group of its own, as a build would.
    let mut command = Command::new("sleep");
    command.arg("30").process_group(0);
    grandchild::in_own_session(&mut command, "sleep 0.5; exec tail /dev/zero");
    let mut agent = command.spawn().unwrap();
    let pgid = agent.id() as i64;
    meter.sample(pgid);
    meter.limit(64 << 20, None);
    let run_dir = base.join("run-test-run");
    // With swap the kernel squeezes a run at its limit instead of killing
    // in it; no swap for this group, so the limit is the end.
    let _ = fs::write(run_dir.join("memory.swap.max"), "0");
    let read = |name: &str| fs::read_to_string(run_dir.join(name)).unwrap();
    assert_eq!(read("memory.max").trim(), (64u64 << 20).to_string());
    assert!(read("cgroup.procs")
        .lines()
        .any(|pid| pid == pgid.to_string()));
    let mut killed = 0;
    for _ in 0..200 {
        killed = meter.oom_kills();
        if killed > 0 {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    // The kernel took the run's process; the agent and this test go on.
    assert!(killed > 0, "nothing was killed at the limit");
    assert!(
        agent.try_wait().unwrap().is_none(),
        "the agent died with its build"
    );
    let body = meter.attach(serde_json::json!({"status": "failed", "error": "exit 1"}));
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .starts_with("out of memory:"),
        "{body}"
    );
    meter.close_group();
    let _ = agent.wait();
    assert!(!run_dir.exists(), "the run's group was left behind");
}

/// The real thing: a child that puts its own child in a new process
/// group, as both harnesses do with the commands they run.
#[cfg(target_os = "linux")]
#[test]
fn a_real_grandchild_in_its_own_group_is_measured_with_the_run() {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("sleep");
    command.arg("30").process_group(0);
    grandchild::in_own_session(&mut command, "exec sleep 30");
    let mut child = command.spawn().unwrap();
    let pgid = child.id() as i64;
    let meter = Meter::new(Need::DEFAULT);
    let mut groups = Vec::new();
    for _ in 0..100 {
        meter.sample(pgid);
        groups = meter.groups();
        if groups.len() >= 2 {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    for group in &groups {
        let _ = Command::new("kill")
            .args(["-9", &format!("-{group}")])
            .status();
    }
    let _ = child.wait();
    assert!(groups.contains(&pgid), "{groups:?}");
    assert!(groups.len() >= 2, "only {groups:?} was seen");
}

#[test]
fn a_proc_stat_line_names_its_group_cpu_and_memory() {
    // A command name with a space and a parenthesis in it.
    let line = "4242 (tokio (rt) 1) S 4200 4100 4100 0 -1 4194560 1200 0 0 0 250 50 30 20 20 0 8 0 123456 987654321 1000 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0";
    let process = parse_proc_stat(line, 4096, 100.0).unwrap();
    assert_eq!(process.pid, 4242);
    assert_eq!(process.start, 123456);
    assert_eq!(process.ppid, 4200);
    assert_eq!(process.pgrp, 4100);
    assert_eq!(process.rss_bytes, 1000 * 4096);
    assert_eq!(process.own_cpu_secs, 3.0);
    assert_eq!(process.children_cpu_secs, 0.5);
    assert_eq!(parse_proc_stat("garbage", 4096, 100.0), None);
}

#[test]
fn meminfo_gives_total_and_available() {
    let text = "MemTotal:       16318412 kB\nMemFree:         1000000 kB\nMemAvailable:    8000000 kB\nBuffers:          100 kB\n";
    assert_eq!(
        parse_meminfo(text),
        Some((16_318_412 * 1024, 8_000_000 * 1024))
    );
    assert_eq!(parse_meminfo("MemTotal: 1 kB\n"), None);
}

#[test]
fn vm_stat_counts_free_and_inactive_pages() {
    let text = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               10.\nPages active:                            500.\nPages inactive:                            5.\nPages speculative:                         7.\n";
    assert_eq!(parse_vm_stat(text), Some(15 * 16384));
}

#[test]
fn ps_output_reads_on_linux_and_macos() {
    assert_eq!(parse_ps_time("00:00:01"), Some(1.0));
    assert_eq!(parse_ps_time("1-02:03:04"), Some(86_400.0 + 7_384.0));
    assert_eq!(parse_ps_time("0:01.50"), Some(1.5));
    assert_eq!(parse_ps_time("12:34"), Some(754.0));
    let text = "    1     0     1  1200 00:00:05\n  300     1   300  2048   0:02.50\nbroken line\n";
    let processes = parse_ps(text);
    assert_eq!(processes.len(), 2);
    assert_eq!(processes[1].pid, 300);
    assert_eq!(processes[1].pgrp, 300);
    assert_eq!(processes[1].rss_bytes, 2048 * 1024);
    assert_eq!(processes[1].own_cpu_secs, 2.5);
}

#[test]
fn df_output_gives_total_and_available() {
    let text = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/sda1        199820316 173738436  15885416      92% /\n";
    assert_eq!(
        parse_df(text),
        Some((199_820_316 * 1024, 15_885_416 * 1024))
    );
    let spaced = "Filesystem 1024-blocks Used Available Capacity Mounted on\nmap auto home 100 40 60 40% /System/Volumes/Data/home dir\n";
    assert_eq!(parse_df(spaced), Some((100 * 1024, 60 * 1024)));
    assert_eq!(parse_df("Filesystem\n"), None);
}

fn process(pid: i64, ppid: i64, own: f64, children: f64) -> ProcessUse {
    ProcessUse {
        pid,
        start: 1,
        ppid,
        pgrp: 1,
        rss_bytes: 100,
        own_cpu_secs: own,
        children_cpu_secs: children,
    }
}

#[test]
fn a_reaped_child_is_counted_once_and_an_orphan_is_kept() {
    let mut cpu = CpuTracker::default();
    cpu.observe(&[process(1, 0, 1.0, 0.0), process(2, 1, 4.0, 0.0)]);
    assert_eq!(cpu.seconds(), 5.0);
    // The parent reaped the child: its time moved into the parent's.
    cpu.observe(&[process(1, 0, 1.5, 5.0), process(3, 99, 2.0, 0.0)]);
    assert_eq!(cpu.seconds(), 8.5);
    // The orphan's parent is not in the group, so its time is kept.
    cpu.observe(&[process(1, 0, 2.0, 5.0)]);
    assert_eq!(cpu.seconds(), 9.0);
}

/// A child and its parent that exit between two samples: the grandparent
/// reaped the parent, which had reaped the child, so both are in the
/// grandparent's children time and neither counts again.
#[test]
fn a_reaped_subtree_is_counted_once() {
    let mut cpu = CpuTracker::default();
    cpu.observe(&[
        process(1, 0, 1.0, 0.0),
        process(2, 1, 2.0, 0.0),
        process(3, 2, 4.0, 0.0),
    ]);
    assert_eq!(cpu.seconds(), 7.0);
    cpu.observe(&[process(1, 0, 1.0, 6.5)]);
    assert_eq!(cpu.seconds(), 7.5);
}

/// A pid the system handed to a new process is a new process: it does
/// not inherit the old one's time, and the old one's time is kept.
#[test]
fn a_reused_pid_starts_from_nothing() {
    let mut cpu = CpuTracker::default();
    cpu.observe(&[process(1, 0, 1.0, 0.0), process(2, 99, 9.0, 0.0)]);
    let reused = ProcessUse {
        start: 2,
        ..process(2, 99, 0.5, 0.0)
    };
    cpu.observe(&[process(1, 0, 1.0, 0.0), reused]);
    assert_eq!(cpu.seconds(), 10.5);
}

#[test]
fn a_meter_reports_peak_memory_cores_and_growth() {
    let meter = Meter::new(Need::DEFAULT);
    assert_eq!(meter.report(), json!({}), "nothing measured, nothing said");
    let start = Instant::now();
    meter.observe(&[process(1, 0, 0.0, 0.0), process(2, 1, 0.0, 0.0)], start);
    meter.observe(&[process(1, 0, 3.0, 0.0)], start + Duration::from_secs(2));
    assert_eq!(meter.rss(), 100);
    meter.watch_disk(Path::new("/nonexistent"), 1_000);
    meter.disk_after(400);
    let body = meter.attach(json!({ "status": "succeeded" }));
    assert_eq!(body["status"], "succeeded");
    assert_eq!(body["peakMemoryBytes"], 200);
    assert_eq!(body["cpuCores"], 1.5);
    assert_eq!(body["diskGrowthBytes"], 0);
}

#[test]
fn a_meter_walks_the_growth_of_its_checkout() {
    let dir = env::temp_dir().join(format!("hulahoop-grown-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("before"), [0u8; 40]).unwrap();
    let meter = Meter::new(Need::DEFAULT);
    meter.sample_disk();
    assert_eq!(meter.live_use().grown, 0, "nothing watched, nothing grown");
    meter.watch_disk(&dir, dir_size(&dir));
    fs::write(dir.join("built"), [0u8; 100]).unwrap();
    meter.sample_disk();
    assert_eq!(meter.live_use().grown, 100);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn capacity_keeps_the_reserve_and_room_for_live_runs() {
    let host = Host {
        memory_total: 16 * GIB,
        memory_available: 10 * GIB,
        disk_total: 100 * GIB,
        disk_available: 30 * GIB,
        cores: 8.0,
    };
    let live = [LiveUse {
        need: Need {
            memory_bytes: 3 * GIB,
            disk_bytes: 4 * GIB,
            cpu_cores: 1.5,
            max_cores: None,
            rank: Rank::UNRANKED,
            light: false,
        },
        rss: GIB,
        grown: GIB,
    }];
    let room = capacity(&host, &live, 4);
    let reserve = 16 * GIB / 100 * 15;
    assert_eq!(room["memoryBytes"], 10 * GIB - reserve - 2 * GIB);
    // The gigabyte the checkout grew is already used on the disk, so
    // only the rest of the need is kept for it.
    assert_eq!(room["diskBytes"], 30 * GIB - 10 * GIB - 3 * GIB);
    assert_eq!(room["cpuCores"], 6.5);
    assert_eq!(room["maxRuns"], 4);
    assert_eq!(room["running"], 1);
    assert_eq!(room["pressure"], false);
    // With the run gone, its memory and its checkout's growth come back.
    assert_eq!(room["idleMemoryBytes"], 11 * GIB - reserve);
    assert_eq!(room["idleDiskBytes"], 31 * GIB - 10 * GIB);
    // The raw figures let the server say what "free" means.
    assert_eq!(room["hostMemoryBytes"], 10 * GIB);
    assert_eq!(room["hostDiskBytes"], 30 * GIB);
    assert_eq!(room["memoryReserveBytes"], reserve);
    assert_eq!(room["diskReserveBytes"], disk_reserve(&host));

    // Inside the reserve the host is under pressure, and says so: a live
    // run that merely reserved the room is not the same thing.
    let pressed = Host {
        memory_available: GIB,
        ..host
    };
    assert_eq!(capacity(&pressed, &[], 4)["memoryBytes"], 0);
    assert_eq!(capacity(&pressed, &[], 4)["pressure"], true);
    let reserved = [LiveUse {
        need: Need {
            memory_bytes: 64 * GIB,
            ..live[0].need
        },
        ..live[0]
    }];
    let full = capacity(&host, &reserved, 4);
    assert_eq!(full["memoryBytes"], 0);
    assert_eq!(full["pressure"], false);

    // A big disk keeps 10 GiB, a small one 5 GiB.
    let big = Host {
        disk_total: 200 * GIB,
        ..host
    };
    assert_eq!(disk_reserve(&big), 10 * GIB);
    let small = Host {
        disk_total: 20 * GIB,
        ..host
    };
    assert_eq!(disk_reserve(&small), 5 * GIB);
}

#[test]
fn a_claim_envelope_without_a_need_reserves_the_defaults() {
    assert_eq!(Need::from_envelope(&Value::Null), Need::DEFAULT);
    let need = Need::from_envelope(&json!({ "memoryBytes": 5, "diskBytes": 6, "cpuCores": 0.5 }));
    assert_eq!(
        need,
        Need {
            memory_bytes: 5,
            disk_bytes: 6,
            cpu_cores: 0.5,
            max_cores: None,
            rank: Rank::UNRANKED,
            light: false,
        }
    );
    // The limit on its cores travels with the need.
    let limited = Need::from_envelope(&json!({ "memoryBytes": 5, "maxCores": 5 }));
    assert_eq!(limited.max_cores, Some(5));
}

#[test]
fn a_claim_envelope_carries_the_rank_and_an_older_one_is_unranked() {
    let need = Need::from_envelope(&json!({
        "memoryBytes": 1, "diskBytes": 2, "cpuCores": 1.0,
        "rank": { "tier": 1, "dueDay": 20000, "priority": 2, "queuedAtMs": 1234 }
    }));
    assert_eq!(
        need.rank,
        Rank {
            tier: 1,
            due_day: 20000,
            priority: 2,
            family: 1,
            queued_ms: 1234
        }
    );
    let none = Need::from_envelope(&json!({
        "memoryBytes": 1, "rank": { "tier": 0, "priority": 0, "queuedAtMs": 5 }
    }));
    assert_eq!(none.rank.due_day, u32::MAX, "no milestone date sorts last");
    let old = Need::from_envelope(&json!({ "memoryBytes": 1 }));
    assert_eq!(old.rank, Rank::UNRANKED);
    assert_eq!(Need::from_envelope(&Value::Null).rank, Rank::UNRANKED);
}
