//! Why a run stopped, as a name the runner sends and the server stores.
//!
//! The server decides a run's retry and whether it counts toward the run cap
//! from this kind, never from the wording of the run's error: the sentences
//! are for people and may be reworded.

/// The reason a run ended without succeeding, sent as `stop_kind` in a run's
/// completion and stored in `runs.stop_kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StopKind {
    /// The runner stopped heartbeating (written by the server).
    HostLost,
    /// The report of the run's end was refused.
    ReportRefused,
    /// The server could not finish the run (written by the server).
    ServerError,
    /// Stopped for memory beside other runs; queued again.
    MemoryQueued,
    /// The only run, stopped for memory.
    MemoryLone,
    /// Hulahoop's tools did not answer the run.
    ToolsUnreachable,
    /// The repository's setup command failed and the agent did not start.
    Setup,
    /// The run ran out of time.
    Timeout,
    /// Stopped because the disk was nearly full.
    Disk,
    /// The run wrote more than its limits allow.
    OutputLimit,
    /// The turn left conflicts in the checkout.
    Conflicts,
    /// The harness was killed by a signal.
    Signal,
    /// The harness exited non-zero by itself.
    Quit,
    /// The runner itself failed.
    RunnerError,
    /// A light run held more memory than a turn starts with, without asking
    /// for build room.
    OverAllowance,
    /// The run waited too long for build room.
    RoomWait,
}

/// Every kind with its wire name; `as_str` and `parse` both read this table.
const NAMES: [(StopKind, &str); 16] = [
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

impl StopKind {
    /// The snake_case name this kind goes by on the wire and in the database.
    pub fn as_str(self) -> &'static str {
        NAMES
            .iter()
            .find(|(kind, _)| *kind == self)
            .map_or("", |(_, name)| name)
    }

    /// Reads a wire name; a name this build does not know (a newer runner's)
    /// is none rather than an error, so the report is never refused for it.
    pub fn parse(name: &str) -> Option<StopKind> {
        NAMES
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(kind, _)| *kind)
    }
}
