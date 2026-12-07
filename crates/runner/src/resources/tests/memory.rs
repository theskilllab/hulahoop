//! A run's meter keeps every process of the run in its group, says what the
//! run holds and its largest process, and keeps a memory stop's reason
//! first.

use crate::resources::{Meter, Need, ProcessUse};
use crate::shares::{Groups, RunGroup};
use serde_json::{json, Value};
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process;
#[cfg(target_os = "linux")]
use std::process::Command;
#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;
use std::time::Instant;
use std::{env, fs};
use uuid::Uuid;

/// A plain directory standing in for the runner's control group, and the
/// group of the run `name` inside it.
fn plain_group(tag: &str, name: &str) -> (PathBuf, RunGroup) {
    let base = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join("cgroup.procs"), "").unwrap();
    let group = Groups::adopt(&base).unwrap().for_run(name).unwrap();
    (base, group)
}

fn process_of(pid: i64, rss_bytes: u64) -> ProcessUse {
    ProcessUse {
        pid,
        start: 1,
        ppid: 0,
        pgrp: 1,
        rss_bytes,
        own_cpu_secs: 0.0,
        children_cpu_secs: 0.0,
    }
}

fn error_lines(body: &Value) -> Vec<String> {
    body["error"]
        .as_str()
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

/// A run's processes born before it was first sampled are moved into its
/// group by the next sample; one already listed is left as it is.
#[cfg(target_os = "linux")]
#[test]
fn a_sample_moves_the_runs_strays_into_its_group() {
    let (base, group) = plain_group("strays", "strays");
    let procs = base.join("run-strays/cgroup.procs");
    let meter = Meter::new(Need::DEFAULT);
    meter.join(group);
    let mut leader = Command::new("sh")
        .args(["-c", "sleep 30 & wait"])
        .process_group(0)
        .spawn()
        .unwrap();
    let pgid = i64::from(leader.id());
    let child = (0..100)
        .find_map(|_| {
            let found = child_of(pgid);
            if found.is_none() {
                thread::sleep(Duration::from_millis(20));
            }
            found
        })
        .expect("the leader started its child");
    // The leader is in the group already; its child, born first, is not.
    fs::write(&procs, pgid.to_string()).unwrap();

    meter.sample(pgid);

    let written = fs::read_to_string(&procs).unwrap();
    let _ = Command::new("kill").arg(child.to_string()).status();
    let _ = leader.kill();
    let _ = leader.wait();
    let _ = fs::remove_dir_all(&base);
    // A plain file keeps the last pid written: the stray, not the leader.
    assert_eq!(written, child.to_string());
}

#[cfg(target_os = "linux")]
fn child_of(parent: i64) -> Option<i64> {
    fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid: i64 = entry.file_name().to_str()?.parse().ok()?;
        let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
        let after = &stat[stat.rfind(')')? + 2..];
        let ppid: i64 = after.split_whitespace().nth(1)?.parse().ok()?;
        (ppid == parent).then_some(pid)
    })
}

/// Without a group, what a run holds is what its processes hold; with one,
/// it is the group's figure.
#[test]
fn what_a_run_holds_comes_from_its_group_or_its_processes() {
    let meter = Meter::new(Need::DEFAULT);
    meter.observe(&[process_of(1, 300), process_of(2, 700)], Instant::now());
    assert_eq!(meter.held(), 1000);

    let (base, group) = plain_group("held-meter", "held");
    let dir = base.join("run-held");
    fs::write(dir.join("memory.current"), "5000\n").unwrap();
    fs::write(dir.join("memory.stat"), "anon 3000\nfile 2000\nshmem 500\n").unwrap();
    meter.join(group);
    assert_eq!(meter.held(), 3500);
    let _ = fs::remove_dir_all(&base);
}

/// The largest process of the last sample is named by what the kernel calls
/// it, never by its command line.
#[cfg(target_os = "linux")]
#[test]
fn the_largest_process_is_named_and_sized() {
    let meter = Meter::new(Need::DEFAULT);
    assert_eq!(meter.largest(), None);
    let own = i64::from(process::id());
    meter.observe(
        &[process_of(own, 900 << 20), process_of(i64::MAX, 100 << 20)],
        Instant::now(),
    );
    let comm = fs::read_to_string(format!("/proc/{own}/comm")).unwrap();
    assert_eq!(
        meter.largest(),
        Some((comm.trim_end().to_string(), 900 << 20))
    );
}

/// A run the memory guard stopped keeps that reason as the first line, the
/// line the server pins and reads; the kernel's kills come second. Any other
/// failure still opens with the kernel's kills.
#[test]
fn a_memory_stop_stays_the_first_line_beside_the_kernels_kills() {
    let (base, group) = plain_group("attach", "attach");
    fs::write(
        base.join("run-attach/memory.events"),
        "low 0\nhigh 0\nmax 3\noom 2\noom_kill 2\n",
    )
    .unwrap();
    let meter = Meter::new(Need::DEFAULT);
    meter.join(group);
    for stop in [
        "the host ran out of memory, so this run was stopped: it was the lowest-ranked one running. It is queued again and starts by itself when there is room. The host had 498 MB available (stalled 31% of the time).",
        "this run was stopped because the host ran out of memory and it was the only run, so it is not started again by itself. The host had 498 MB available of 15934 MB (stall figure unknown); the run held 8120 MB. Free memory on the host or give the build fewer jobs, then resume.",
    ] {
        let body = meter.attach(json!({ "status": "failed", "error": stop }));
        let lines = error_lines(&body);
        assert_eq!(lines[0], stop);
        assert!(lines[1].starts_with("out of memory: the kernel stopped 2"), "{body}");
    }
    let body = meter.attach(json!({ "status": "failed", "error": "exit 1" }));
    let lines = error_lines(&body);
    assert!(
        lines[0].starts_with("out of memory: the kernel stopped 2"),
        "{body}"
    );
    assert_eq!(lines[1], "exit 1");
    let _ = fs::remove_dir_all(Path::new(&base));
}

/// On a real delegated group: a run spawned into its group is there with
/// what it started before it was ever sampled, and so is a grandchild.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a delegated control group"]
fn a_run_spawned_into_a_real_group_is_there_with_its_grandchild() {
    let own = fs::read_to_string("/proc/self/cgroup").unwrap();
    let path = own
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .unwrap();
    let base = Path::new("/sys/fs/cgroup").join(path.trim_start_matches('/'));
    let meter = Meter::new(Need::DEFAULT);
    meter.join(Groups::adopt(&base).unwrap().for_run("born").unwrap());
    let mut command = Command::new("sh");
    command
        .args(["-c", "sh -c 'sleep 30; :' & wait"])
        .process_group(0);
    meter.enter_group(&mut command);
    let mut leader = command.spawn().unwrap();
    let pgid = i64::from(leader.id());
    let grandchild = (0..100)
        .find_map(|_| {
            let found = child_of(pgid).and_then(child_of);
            if found.is_none() {
                thread::sleep(Duration::from_millis(20));
            }
            found
        })
        .expect("the leader's child started its own");

    let listed = fs::read_to_string(base.join("run-born/cgroup.procs")).unwrap();
    let _ = Command::new("kill").arg(grandchild.to_string()).status();
    let _ = leader.kill();
    let _ = leader.wait();
    meter.close_group();
    let listed: Vec<&str> = listed.lines().collect();
    assert!(listed.contains(&pgid.to_string().as_str()), "{listed:?}");
    assert!(
        listed.contains(&grandchild.to_string().as_str()),
        "{listed:?}"
    );
}
