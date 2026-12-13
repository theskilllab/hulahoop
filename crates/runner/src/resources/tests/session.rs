//! The helper the meter's process tests rely on: the agent's child sits in a
//! session and group of its own, with the agent as its parent.

use crate::resources::grandchild;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;
use std::{fs, thread};

/// The parent, group and session of `pid`, read from `/proc/<pid>/stat`.
fn ids(pid: i64) -> Option<(i64, i64, i64)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<i64> = stat[stat.rfind(')')? + 4..]
        .split(' ')
        .take(3)
        .map(|field| field.parse().ok())
        .collect::<Option<_>>()?;
    Some((fields[0], fields[1], fields[2]))
}

/// The children of `pid` the kernel lists.
fn children_of(pid: i64) -> Vec<i64> {
    let path = format!("/proc/{pid}/task/{pid}/children");
    let text = fs::read_to_string(path).unwrap_or_default();
    text.split_whitespace()
        .filter_map(|pid| pid.parse().ok())
        .collect()
}

#[test]
fn the_agents_child_leads_a_session_of_its_own() {
    let mut command = Command::new("sleep");
    command.arg("30").process_group(0);
    grandchild::in_own_session(&mut command, "exec sleep 30");
    let mut agent = command.spawn().unwrap();
    let pid = agent.id() as i64;
    let mut build = None;
    for _ in 0..100 {
        build = children_of(pid).first().copied();
        if build.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let shape = build.map(|build| (build, ids(build), ids(pid)));
    for group in [Some(pid), build].into_iter().flatten() {
        let _ = Command::new("kill")
            .args(["-9", &format!("-{group}")])
            .status();
    }
    let _ = agent.wait();
    let (build, build_ids, agent_ids) = shape.expect("the agent started no child");
    let (ppid, pgrp, session) = build_ids.expect("the child's stat was unreadable");
    assert_eq!(ppid, pid, "the child is not the agent's");
    assert_eq!(
        (pgrp, session),
        (build, build),
        "not in a session of its own"
    );
    let (_, agent_group, agent_session) = agent_ids.unwrap();
    assert_eq!(agent_group, pid, "the agent left its own group");
    assert_ne!(agent_session, session);
}
