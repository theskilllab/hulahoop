//! A light run reserves only its allowance until it is granted build room;
//! a grant is applied once and keeps what the first need said about rank
//! and disk when the heartbeat brings only a memory figure.

use crate::resources::{capacity, Host, LiveUse, Meter, Need, Rank};
use serde_json::json;

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

fn host() -> Host {
    Host {
        memory_total: 16 * GIB,
        memory_available: 10 * GIB,
        disk_total: 100 * GIB,
        disk_available: 30 * GIB,
        cores: 8.0,
    }
}

fn ranked() -> Rank {
    Rank {
        due_day: 20000,
        priority: 2,
        queued_ms: 1234,
        tier: 1,
        family: 0,
    }
}

fn light(allowance: u64) -> Need {
    Need {
        memory_bytes: allowance,
        disk_bytes: 2 * GIB,
        cpu_cores: 1.0,
        max_cores: None,
        rank: ranked(),
        light: true,
    }
}

#[test]
fn an_envelope_says_whether_the_run_starts_light() {
    let need = Need::from_envelope(&json!({ "memoryBytes": GIB, "light": true }));
    assert!(need.light);
    assert_eq!(need.memory_bytes, GIB);
    assert!(!Need::from_envelope(&json!({ "memoryBytes": GIB })).light);
    const { assert!(!Need::DEFAULT.light) };
}

#[test]
fn a_light_run_reserves_only_its_allowance_and_is_not_heavy() {
    let granted = LiveUse {
        need: Need {
            memory_bytes: 3 * GIB,
            light: false,
            ..light(0)
        },
        rss: GIB,
        grown: 0,
    };
    let starting = LiveUse {
        need: light(GIB),
        rss: 256 * MIB,
        grown: 0,
    };
    let room = capacity(&host(), &[granted, starting], 4);
    let reserve = 16 * GIB / 100 * 15;
    // The granted run keeps 2 GiB more for itself, the light one the rest of
    // its allowance; nothing of a build it has not asked for.
    assert_eq!(
        room["memoryBytes"],
        10 * GIB - reserve - 2 * GIB - (GIB - 256 * MIB)
    );
    assert_eq!(room["running"], 2);
    assert_eq!(room["heavy"], 1);
    assert_eq!(capacity(&host(), &[starting], 4)["heavy"], 0);
    assert_eq!(capacity(&host(), &[], 4)["heavy"], 0);
}

#[test]
fn a_grant_is_applied_once_and_ends_the_light_start() {
    let meter = Meter::new(light(GIB));
    assert!(meter.is_light());
    assert_eq!(meter.need().memory_bytes, GIB);
    assert_eq!(meter.allowance(), GIB);
    assert!(meter.live_use().need.light);

    let build = Need {
        memory_bytes: 8 * GIB,
        disk_bytes: 6 * GIB,
        cpu_cores: 4.0,
        max_cores: Some(3),
        rank: Rank::UNRANKED,
        light: false,
    };
    assert!(meter.grant(build));
    assert!(!meter.is_light());
    assert_eq!(meter.need(), build);
    assert_eq!(meter.max_cores(), Some(3));
    assert_eq!(meter.live_use().need, build);
    // The allowance is the light start's, whatever was granted since.
    assert_eq!(meter.allowance(), GIB);

    // The first grant wins: a second changes nothing.
    assert!(!meter.grant(Need {
        memory_bytes: 2 * GIB,
        ..build
    }));
    assert_eq!(meter.need(), build);
}

#[test]
fn a_granted_need_is_never_light_even_if_the_envelope_said_so() {
    let meter = Meter::new(light(GIB));
    assert!(meter.grant(light(4 * GIB)));
    assert!(!meter.is_light());
    assert!(!meter.need().light);
    assert_eq!(meter.need().memory_bytes, 4 * GIB);
}

#[test]
fn a_heartbeat_grant_keeps_the_first_needs_rank_and_disk() {
    let meter = Meter::new(light(GIB));
    assert!(meter.grant_memory(Some(8_000_000)));
    assert!(!meter.is_light());
    let need = meter.need();
    assert_eq!(need.memory_bytes, 8_000_000);
    assert_eq!(need.rank, ranked());
    assert_eq!(need.disk_bytes, 2 * GIB);
    assert!(!need.light);
    // Applied already: the next heartbeat's grant is passed over.
    assert!(!meter.grant_memory(Some(9_000_000)));
    assert_eq!(meter.need().memory_bytes, 8_000_000);
}

#[test]
fn a_heartbeat_grant_without_a_figure_takes_the_default_memory() {
    let meter = Meter::new(light(GIB));
    assert!(meter.grant_memory(None));
    assert_eq!(meter.need().memory_bytes, Need::DEFAULT.memory_bytes);
    assert_eq!(meter.need().rank, ranked());
}

#[test]
fn a_run_that_never_started_light_is_not_light() {
    let meter = Meter::new(Need::DEFAULT);
    assert!(!meter.is_light());
    assert!(!meter.capped());
    meter.agent_runs(true);
    assert!(!meter.capped());
}

#[test]
fn a_light_run_is_capped_only_while_its_agent_lives() {
    let meter = Meter::new(light(GIB));
    assert!(!meter.capped(), "setup runs before the agent: no ceiling");
    meter.agent_runs(true);
    assert!(meter.capped());
    meter.agent_runs(false);
    assert!(!meter.capped(), "the format and check commands after it");
    meter.agent_runs(true);
    meter.grant_memory(Some(8 * GIB));
    assert!(!meter.capped(), "a granted run has no light ceiling");
}
