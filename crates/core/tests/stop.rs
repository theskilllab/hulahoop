//! Contract for `hulahoop_core::StopKind`: the names the runner sends as
//! `stop_kind` and the server stores in `runs.stop_kind`.
use hulahoop_core::{StopKind, ROOM_WAIT_MINUTES};

/// Every kind with the name it goes by on the wire.
const KINDS: [(StopKind, &str); 16] = [
    (StopKind::HostLost, "host_lost"),
    (StopKind::ReportRefused, "report_refused"),
    (StopKind::ServerError, "server_error"),
    (StopKind::MemoryQueued, "memory_queued"),
    (StopKind::MemoryLone, "memory_lone"),
    (StopKind::ToolsUnreachable, "tools_unreachable"),
    (StopKind::Setup, "setup"),
    (StopKind::Timeout, "timeout"),
    (StopKind::Disk, "disk"),
    (StopKind::OutputLimit, "output_limit"),
    (StopKind::Conflicts, "conflicts"),
    (StopKind::Signal, "signal"),
    (StopKind::Quit, "quit"),
    (StopKind::RunnerError, "runner_error"),
    (StopKind::OverAllowance, "over_allowance"),
    (StopKind::RoomWait, "room_wait"),
];

#[test]
fn every_kind_round_trips_by_its_name() {
    for (kind, name) in KINDS {
        assert_eq!(kind.as_str(), name);
        assert_eq!(StopKind::parse(name), Some(kind), "{name}");
    }
}

/// A name from a newer runner is read as none, never as an error.
#[test]
fn an_unknown_name_parses_to_none() {
    for name in ["", "Host_Lost", "host lost", "a_kind_from_a_newer_runner"] {
        assert_eq!(StopKind::parse(name), None, "{name:?}");
    }
}

/// How long a run may wait for build room before it is stopped as `room_wait`.
#[test]
fn a_run_waits_for_build_room_four_hours_at_most() {
    assert_eq!(ROOM_WAIT_MINUTES, 240);
}
