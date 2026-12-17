//! The one table the server reads a run's ending from: the run's stop kind
//! decides its failure category (and so whether it counts toward the run
//! cap) and whether the sweep tries it once more. Never the error's words,
//! which are for people; only the harness's own words still label a
//! provider failure, and that decides nothing but the cost screen's label.

use hulahoop_core::StopKind;

/// The kinds that are the host's passing loss: the sweep tries such a run
/// once more, with its turn given back.
pub(crate) const HOST_LOST: [StopKind; 3] = [
    StopKind::HostLost,
    StopKind::ToolsUnreachable,
    StopKind::MemoryQueued,
];

/// Whether a run that stopped with `kind` was lost to the host.
pub(crate) fn host_lost(kind: Option<StopKind>) -> bool {
    kind.is_some_and(|kind| HOST_LOST.contains(&kind))
}

/// The failure category of a run that stopped with `kind` and `error`, or
/// none for a run with neither. `runner` keeps a run out of the run cap.
pub(crate) fn category(kind: Option<StopKind>, error: Option<&str>) -> Option<&'static str> {
    if kind.is_none() && error.is_none() {
        return None;
    }
    let own = kind.and_then(|kind| match kind {
        StopKind::HostLost
        | StopKind::ToolsUnreachable
        | StopKind::MemoryQueued
        | StopKind::ReportRefused
        | StopKind::ServerError => Some("runner"),
        StopKind::MemoryLone | StopKind::OverAllowance => Some("out_of_memory"),
        StopKind::Setup => Some("setup"),
        StopKind::Timeout | StopKind::RoomWait => Some("timeout"),
        StopKind::OutputLimit => Some("artifact_limit"),
        StopKind::Signal => Some("killed"),
        StopKind::Quit | StopKind::Conflicts | StopKind::Disk | StopKind::RunnerError => None,
    });
    Some(own.unwrap_or_else(|| by_the_harness_s_words(error)))
}

/// `provider` when the first line of `error` (the harness's own words) names
/// the provider or the model; anything after it is the agent's output and
/// says nothing about why it stopped.
fn by_the_harness_s_words(error: Option<&str>) -> &'static str {
    let reason = error
        .and_then(|error| error.lines().next())
        .unwrap_or_default();
    if reason.contains("provider") || reason.contains("model") {
        "provider"
    } else {
        "other"
    }
}
