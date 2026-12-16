//! What a run the memory guard stopped reports, and what the guard logs.
//!
//! The server decides from the run's kind, not from these words: a queued
//! stop is the host's loss and is queued again; a lone run is stopped only
//! when the host is nearly out with nothing else to give way, and restarting
//! it would meet the same wall, so it goes to a person. The words are for
//! people. Each message is one line, since the server pins the first line as
//! the note.

use crate::shares::MemoryGuard;

/// The host's stall figure in words.
fn stall_words(stalled: Option<f64>) -> String {
    match stalled {
        Some(share) => format!("stalled {share:.0}% of the time"),
        None => "stall figure unknown".to_string(),
    }
}

/// Why a run stopped beside others ended: it is queued again.
pub(super) fn memory_stop_queued(free_mb: u64, stalled: Option<f64>) -> String {
    format!(
        "the host ran out of memory, so this run was stopped: it was the lowest-ranked one running. It is queued again and starts by itself when there is room. The host had {free_mb} MB available ({}).",
        stall_words(stalled)
    )
}

/// Why the only run ended: it goes to a person, with what the host had,
/// what the run held and its largest process (by name and size in MB).
pub(super) fn memory_stop_lone(
    free_mb: u64,
    total_mb: u64,
    stalled: Option<f64>,
    held_mb: u64,
    largest: Option<(&str, u64)>,
) -> String {
    let largest = largest
        .map(|(name, mb)| format!(", {mb} MB of it in {name}"))
        .unwrap_or_default();
    format!(
        "this run was stopped because the host ran out of memory and it was the only run, so it is not started again by itself. The host had {free_mb} MB available of {total_mb} MB ({}); the run held {held_mb} MB{largest}. Free memory on the host or give the build fewer jobs, then resume.",
        stall_words(stalled)
    )
}

/// Logs one step of the memory guard on `run_id`, with the figures it was
/// taken on, so it can be told afterwards whether the host was struggling.
pub(super) fn log_memory_step(step: MemoryGuard, run_id: &str, free_mb: u64, stalled: Option<f64>) {
    match step {
        MemoryGuard::Fine => {}
        MemoryGuard::Pause(_) => {
            tracing::warn!(run_id, free_mb, stalled = ?stalled, "the host is short of memory; pausing the lowest-ranked run's builds so the others can finish")
        }
        MemoryGuard::Resume(_) => {
            tracing::info!(run_id, free_mb, stalled = ?stalled, "there is memory again, or nobody left to wait for; the paused run goes on")
        }
        MemoryGuard::Stop(_) => {
            tracing::warn!(run_id, free_mb, stalled = ?stalled, "the host is nearly out of memory; stopping the lowest-ranked run, which is queued again")
        }
        MemoryGuard::StopLone(_) => {
            tracing::warn!(run_id, free_mb, stalled = ?stalled, "the host is nearly out of memory; stopping the only run, which goes to a person")
        }
    }
}

/// Why a light run ended: it held more than its allowance without asking
/// for build room, so it is started again and told to ask first. Figures in
/// whole MB, the largest process by name and size.
pub(super) fn over_allowance_message(
    allowance_mb: u64,
    held_mb: u64,
    largest: Option<(&str, u64)>,
) -> String {
    let largest = largest
        .map(|(name, mb)| format!(", {mb} MB of it in {name}"))
        .unwrap_or_default();
    format!(
        "this run was stopped because it used more than the {allowance_mb} MB a turn starts with, without asking for build room: it held {held_mb} MB{largest}. It is started again by itself and told to ask first."
    )
}
