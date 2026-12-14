//! Contract for `hulahoop_core::StopKind`: the names the runner sends as
//! `stop_kind` and the server stores in `runs.stop_kind`.
use hulahoop_core::StopKind;

/// Every kind with the name it goes by on the wire.
const KINDS: [(StopKind, &str); 14] = [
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
