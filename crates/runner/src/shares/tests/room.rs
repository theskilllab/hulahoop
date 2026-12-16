//! A light run is left out of the split of cores: it keeps every core, and
//! the runs that were granted build room share the cores among themselves.

use crate::shares::{core_shares, light_limits, room_shares, LIGHT_HEADROOM};

const GIB: u64 = 1 << 30;

#[test]
fn light_runs_are_left_out_of_the_split() {
    let cores: Vec<usize> = (0..8).collect();
    assert_eq!(
        room_shares(&cores, &[None; 3], &[false, true, false]),
        vec![vec![0, 1, 2, 3], cores.clone(), vec![4, 5, 6, 7]]
    );
}

#[test]
fn with_no_light_run_the_split_is_the_even_one() {
    let cores: Vec<usize> = (0..8).collect();
    let limits = [None, Some(2), None];
    assert_eq!(
        room_shares(&cores, &limits, &[false; 3]),
        core_shares(&cores, &limits)
    );
}

#[test]
fn light_runs_alone_each_have_every_core() {
    let cores: Vec<usize> = (0..8).collect();
    assert_eq!(
        room_shares(&cores, &[None; 2], &[true, true]),
        vec![cores.clone(), cores.clone()]
    );
}

#[test]
fn a_granted_runs_limit_holds_beside_a_light_run() {
    let cores: Vec<usize> = (0..8).collect();
    assert_eq!(
        room_shares(&cores, &[None, Some(3)], &[true, false]),
        vec![cores.clone(), vec![0, 1, 2]]
    );
}

#[test]
fn a_light_runs_hard_limit_is_its_allowance_and_headroom_and_it_has_no_soft_one() {
    assert_eq!(LIGHT_HEADROOM, 512 << 20);
    assert_eq!(light_limits(10 * GIB, GIB), (GIB + LIGHT_HEADROOM, None));
    // The host's own limit wins when it is lower.
    assert_eq!(light_limits(GIB, GIB), (GIB, None));
}
