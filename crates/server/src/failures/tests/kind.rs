//! The one table the server reads a run's ending from (the plan's "What
//! each kind decides"), one assertion per row.

use crate::failures::kind::{category, host_lost, HOST_LOST};
use hulahoop_core::StopKind;

/// Wording no matcher knows, so only the kind can decide.
const ANY: Option<&str> = Some("Reworded on purpose.");

#[test]
fn each_kind_files_its_category() {
    for (kind, filed) in [
        (StopKind::HostLost, "runner"),
        (StopKind::ToolsUnreachable, "runner"),
        (StopKind::MemoryQueued, "runner"),
        (StopKind::MemoryLone, "out_of_memory"),
        (StopKind::ReportRefused, "runner"),
        (StopKind::ServerError, "runner"),
        (StopKind::Setup, "setup"),
        (StopKind::Timeout, "timeout"),
        (StopKind::OutputLimit, "artifact_limit"),
        (StopKind::Signal, "killed"),
        (StopKind::Quit, "other"),
        (StopKind::Conflicts, "other"),
        (StopKind::Disk, "other"),
        (StopKind::RunnerError, "other"),
        (StopKind::OverAllowance, "out_of_memory"),
        (StopKind::RoomWait, "timeout"),
    ] {
        assert_eq!(category(Some(kind), ANY), Some(filed), "{kind:?}");
    }
}

/// The `provider` keyword reads the harness's words, so it still applies to
/// the kinds that have no category of their own, and to none.
#[test]
fn the_provider_keyword_still_reads_the_harness_s_words() {
    let harness = Some("the provider rejected the model\nmore");
    for kind in [
        Some(StopKind::Quit),
        Some(StopKind::Conflicts),
        Some(StopKind::Disk),
        Some(StopKind::RunnerError),
        None,
    ] {
        assert_eq!(category(kind, harness), Some("provider"), "{kind:?}");
    }
    // Only the first line is read.
    assert_eq!(
        category(Some(StopKind::Quit), Some("exit\nthe provider said no")),
        Some("other")
    );
    // A kind with its own category is not overruled by the words.
    assert_eq!(
        category(Some(StopKind::MemoryLone), harness),
        Some("out_of_memory")
    );
}

/// No sentence fallback: the old openings without a kind are ordinary.
#[test]
fn without_a_kind_the_old_openings_decide_nothing() {
    for error in [
        "the runner stopped heartbeating, so the run was declared dead",
        "the host ran out of memory, so this run was stopped",
        "this run was stopped because the host ran out of memory",
        "the run could not reach Hulahoop's tools: 503",
        "the server refused the runner's report of how this run ended (x)",
    ] {
        assert_eq!(category(None, Some(error)), Some("other"), "{error}");
    }
    assert_eq!(category(None, None), None);
}

#[test]
fn only_the_host_s_passing_losses_are_tried_once_more() {
    for kind in [
        StopKind::HostLost,
        StopKind::ToolsUnreachable,
        StopKind::MemoryQueued,
    ] {
        assert!(host_lost(Some(kind)), "{kind:?}");
        assert!(HOST_LOST.contains(&kind), "{kind:?}");
    }
    for kind in [
        StopKind::MemoryLone,
        StopKind::ReportRefused,
        StopKind::ServerError,
        StopKind::Setup,
        StopKind::Timeout,
        StopKind::OutputLimit,
        StopKind::Signal,
        StopKind::Quit,
        StopKind::Conflicts,
        StopKind::Disk,
        StopKind::RunnerError,
        StopKind::OverAllowance,
        StopKind::RoomWait,
    ] {
        assert!(!host_lost(Some(kind)), "{kind:?}");
    }
    assert!(!host_lost(None));
    assert_eq!(HOST_LOST.len(), 3);
}
