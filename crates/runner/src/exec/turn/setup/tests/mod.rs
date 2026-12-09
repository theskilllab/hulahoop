//! The rule for a failed setup, case by case. The turns that exercise it
//! end to end are in `exec/tests/setup_failure.rs`.

use super::*;

fn failure(repairable: bool) -> SetupFailure {
    SetupFailure {
        reason: "The repository's setup command failed (exit 1): `x`.\nboom".to_string(),
        repairable,
    }
}

fn conflicted() -> Vec<String> {
    vec!["a.txt".to_string()]
}

#[test]
fn a_repairable_failure_starts_the_agent_on_conflicts_or_the_task_s_work() {
    assert!(agent_starts(&failure(true), &conflicted(), false));
    assert!(agent_starts(&failure(true), &[], true));
}

#[test]
fn a_repairable_failure_on_the_base_s_tree_does_not_start_the_agent() {
    assert!(!agent_starts(&failure(true), &[], false));
}

/// A missing program or a setup that ran out of time: not even a
/// conflicted checkout holding the task's work starts the agent.
#[test]
fn a_failure_outside_the_tree_never_starts_the_agent() {
    assert!(!agent_starts(&failure(false), &conflicted(), true));
    assert!(!agent_starts(&failure(false), &[], true));
}

#[test]
fn the_note_says_what_to_do_first() {
    let with_conflicts = setup_note("just setup", &failure(true), &conflicted());
    assert!(with_conflicts.contains("`just setup`"), "{with_conflicts}");
    assert!(with_conflicts.contains("boom"), "{with_conflicts}");
    assert!(
        with_conflicts.contains("Resolve the conflicts"),
        "{with_conflicts}"
    );
    assert!(with_conflicts.contains("ask_question"), "{with_conflicts}");
    let without = setup_note("just setup", &failure(true), &[]);
    assert!(
        without.contains("own changes may have broken it"),
        "{without}"
    );
}
