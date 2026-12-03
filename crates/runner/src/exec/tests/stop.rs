use super::run_groups;
use nix::unistd;

/// Stopping a run signals the agent's group and the groups of what it
/// started, each once, and never the runner's own.
#[test]
fn a_run_is_stopped_group_by_group_but_never_the_runner() {
    let own = unistd::getpgrp().as_raw() as i64;
    assert_eq!(run_groups(100, &[100, 200, 300]), vec![100, 200, 300]);
    assert_eq!(run_groups(100, &[]), vec![100]);
    assert_eq!(run_groups(100, &[200, own, 1, 0, -5, 200]), vec![100, 200]);
    assert!(run_groups(own, &[own]).is_empty());
}
