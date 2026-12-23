//! The one note pinned on a task whose turn failed: each thing said once, the
//! decision model's reading woven into the opening, and no rule anywhere.

use super::repo_less::{fixture, task};
use crate::engine::failed_turn::{failure_note, Ended};
use crate::failures::{FailureReading, Source};
use crate::model::Run;
use crate::services::run_readings::RunReading;
use chrono::Utc;
use hulahoop_core::SETUP_FAILURE_OPENING;
use std::fs;
use uuid::Uuid;

const TIMEOUT_LINE: &str = "the agent did not finish within 120 minutes and was stopped";
const CONFLICT_LINE: &str = "CONFLICT (content): Merge conflict in Cargo.lock";
const TIMEOUT_OPENING: &str =
    "**Developer's run failed:** the run took longer than it was allowed (as Jev reads it, 0.99).";
pub(super) const RESUME: &str = "Resume runs Developer again; the run's output is in its log.";

/// A started run of the Developer, failed with `error`.
pub(super) async fn failed_run(tag: &str, error: &str) -> Run {
    let (directory, engine, workspace, developer) = fixture(tag).await;
    let issue = task(&engine, workspace, 1).await;
    let mut run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    run.error = Some(error.to_string());
    let _ = fs::remove_dir_all(directory);
    run
}

/// A stored reading as the stuck questions leave it.
pub(super) fn stuck(
    cause: &str,
    quote: &str,
    quote_from: &str,
    action: Option<&str>,
) -> RunReading {
    RunReading {
        run_id: Uuid::now_v7(),
        cause: cause.to_string(),
        quote: quote.to_string(),
        quote_from: quote_from.to_string(),
        action: action.map(str::to_string),
        model: "typesafe/jev-1.14".to_string(),
        probability: 0.99,
        created_at: Utc::now(),
    }
}

/// Where `part` first occurs in `note`, failing with the note when it does not.
fn at(note: &str, part: &str) -> usize {
    note.find(part)
        .unwrap_or_else(|| panic!("{part:?} is missing from:\n{note}"))
}

/// Each part occurs, in the order given.
fn assert_in_order(note: &str, parts: &[&str]) {
    let positions: Vec<usize> = parts.iter().map(|part| at(note, part)).collect();
    for (pair, part) in positions.windows(2).zip(parts.iter().skip(1)) {
        assert!(pair[0] < pair[1], "{part:?} comes too early in:\n{note}");
    }
}

// --- Done when 1: the error's first line, quoted once -----------------------

#[tokio::test]
async fn a_reading_that_quotes_the_errors_first_line_shows_it_once() {
    let run = failed_run("note-once", TIMEOUT_LINE).await;
    let reading = stuck("timeout", TIMEOUT_LINE, "error", None);

    let note = failure_note("Developer", &run, Ended::default(), None, Some(&reading));

    assert_eq!(
        note,
        format!(
            "**Developer's run failed:** the run took longer than it was allowed \
             (as Jev reads it, 0.99).\n\n> {TIMEOUT_LINE}\n\n{RESUME}"
        )
    );
    assert_eq!(note.matches(TIMEOUT_LINE).count(), 1, "{note}");
    assert!(!note.contains("---"), "{note}");
    assert!(!note.contains("It points at"), "{note}");
}

/// The error's first line, padded, still counts as the same line as the
/// reading's trimmed copy.
#[tokio::test]
async fn the_same_line_is_compared_after_trimming() {
    let run = failed_run("note-trim", &format!("  {TIMEOUT_LINE}  \nmore")).await;
    let reading = stuck("timeout", &format!("{TIMEOUT_LINE} "), "error", None);

    let note = failure_note("Developer", &run, Ended::default(), None, Some(&reading));

    assert!(note.starts_with(TIMEOUT_OPENING), "{note}");
    assert_eq!(note.matches(TIMEOUT_LINE).count(), 1, "{note}");
    assert!(!note.contains("It points at"), "{note}");
}

/// A first line longer than the 300 characters a reading stores: the stored
/// cut is the same line, and the line is quoted once, in full.
#[tokio::test]
async fn a_long_first_line_cut_in_the_reading_is_quoted_once_in_full() {
    let long = format!("{TIMEOUT_LINE}; {}", "x".repeat(400));
    let run = failed_run("note-long", &long).await;
    let cut: String = long.chars().take(300).collect();
    let reading = stuck("timeout", &cut, "error", None);

    let note = failure_note("Developer", &run, Ended::default(), None, Some(&reading));

    assert!(note.starts_with(TIMEOUT_OPENING), "{note}");
    assert!(note.contains(&format!("\n\n> {long}\n\n")), "{note}");
    assert_eq!(note.matches(&cut).count(), 1, "{note}");
    assert!(!note.contains("It points at"), "{note}");
    assert!(!note.contains("---"), "{note}");
}

// --- Done when 2: a line from elsewhere is a second fact --------------------

async fn assert_two_quotes(tag: &str, quote_from: &str, place: &str) {
    let error = "the agent exited with status 1.";
    let run = failed_run(tag, error).await;
    let reading = stuck("conflict", CONFLICT_LINE, quote_from, None);

    let note = failure_note("Developer", &run, Ended::default(), None, Some(&reading));

    assert!(
        note.starts_with(
            "**Developer's run failed:** a file was left in a version-control conflict \
             (as Jev reads it, 0.99).\n\n"
        ),
        "{note}"
    );
    let pointer = format!("It points at this line of {place}:");
    assert_in_order(
        &note,
        &[
            &format!("> {error}"),
            &pointer,
            &format!("> {CONFLICT_LINE}"),
            RESUME,
        ],
    );
    assert!(
        note.contains(&format!("> {error}\n\n{pointer}\n\n> {CONFLICT_LINE}\n\n")),
        "{note}"
    );
    assert_eq!(note.matches(CONFLICT_LINE).count(), 1, "{note}");
    assert!(!note.contains("---"), "{note}");
}

#[tokio::test]
async fn a_reading_from_the_setup_log_follows_the_errors_first_line() {
    assert_two_quotes("note-setup-log", "setup_log", "the setup log").await;
}

#[tokio::test]
async fn a_reading_from_the_runs_output_follows_the_errors_first_line() {
    assert_two_quotes("note-output", "output", "the run's output").await;
}

#[tokio::test]
async fn a_reading_of_another_line_of_the_error_shows_both() {
    let error = "the agent exited with status 1.";
    let other = "error: could not compile `hulahoop-server`";
    let run = failed_run("note-other-line", &format!("{error}\n{other}")).await;
    let reading = stuck("test_failure", other, "error", None);

    let note = failure_note("Developer", &run, Ended::default(), None, Some(&reading));

    assert_in_order(
        &note,
        &[
            "**Developer's run failed:** tests, a build or a check failed (as Jev reads it, 0.99).",
            &format!("> {error}"),
            "It points at this line of the error:",
            &format!("> {other}"),
            RESUME,
        ],
    );
    assert!(!note.contains("---"), "{note}");
}

// --- Done when 3: no reading, today's note word for word --------------------

#[tokio::test]
async fn with_no_reading_the_note_is_todays_word_for_word() {
    let run = failed_run("note-plain", "the agent exited with status 1.\nmore").await;

    assert_eq!(
        failure_note("Developer", &run, Ended::default(), None, None),
        "Developer's run failed:\n\n> the agent exited with status 1.\n\n\
         Resume runs Developer again; the run's output is in its log."
    );
    let again = Ended {
        tried_again: true,
        ..Ended::default()
    };
    assert_eq!(
        failure_note("Developer", &run, again, None, None),
        "Developer's run failed, and failed again when the runner started it once more \
         in the same session:\n\n> the agent exited with status 1.\n\n\
         Resume runs Developer again; the run's output is in its log."
    );
    let mut quota = run.clone();
    quota.failure_category = Some("quota".to_string());
    assert_eq!(
        failure_note("Developer", &quota, Ended::default(), None, None),
        "Developer's run failed:\n\n> the agent exited with status 1.\n\n\
         The agent's plan's usage limit or credit is used up. Wait for it to reset, \
         or give the agent another model. \
         Resume runs Developer again; the run's output is in its log."
    );
}

// --- Done when 4: every kept part, in order ---------------------------------

/// The reading's `fix_setup` action is left out: Hulahoop's own setup
/// sentence after the quoted output already says it, so the note holds one
/// "then resume" instruction about the setup command.
#[tokio::test]
async fn a_setup_stop_keeps_every_part_in_order() {
    let error = format!(
        "{SETUP_FAILURE_OPENING} `just setup` failed with exit code 101.\n\
         Auto-merging Cargo.lock\n{CONFLICT_LINE}"
    );
    let mut run = failed_run("note-order-setup", &error).await;
    run.stop_kind = Some("setup".to_string());
    let reading = stuck("conflict", CONFLICT_LINE, "setup_log", Some("fix_setup"));
    let read = FailureReading {
        category: "setup".to_string(),
        source: Source::Model {
            decision: Uuid::now_v7(),
            model: "typesafe/jev-1.14".to_string(),
            probability: 0.9,
        },
    };
    let ended = Ended {
        ran_again: 2,
        ..Ended::default()
    };

    let note = failure_note("Developer", &run, ended, Some(&read), Some(&reading));

    assert_in_order(
        &note,
        &[
            "**Developer's run failed:** ",
            "It points at this line of the setup log:",
            "```\nAuto-merging Cargo.lock",
            "Fix the repository's setup command in its settings, or what it needs, then resume.",
            "Read as: the checkout could not be set up (Jev, 90%).",
            "Hulahoop ran this turn again by itself 2 times and it failed the same way.",
            RESUME,
        ],
    );
    assert!(note.ends_with(RESUME), "{note}");
    assert!(!note.contains("---"), "{note}");
    assert_eq!(note.matches("then resume.").count(), 1, "{note}");
    assert!(
        !note.contains(
            "Fix the setup command, or what it needs, in the repository's settings, then resume."
        ),
        "{note}"
    );
}

#[tokio::test]
async fn category_advice_comes_before_the_action_and_resume() {
    let mut run = failed_run("note-order-auth", "the agent exited with status 1.").await;
    run.failure_category = Some("auth".to_string());
    let reading = stuck("auth", "401 Unauthorized", "output", Some("edit_task"));

    let note = failure_note("Developer", &run, Ended::default(), None, Some(&reading));

    assert_in_order(
        &note,
        &[
            "> the agent exited with status 1.",
            "> 401 Unauthorized",
            "The agent's login was refused. Check it in Connectors before resuming.",
            "Edit the task so the next turn is told about this, then resume.",
            RESUME,
        ],
    );
    assert!(!note.contains("---"), "{note}");
}

// --- The opening when the runner tried once more ----------------------------

#[tokio::test]
async fn a_reading_after_the_runner_tried_again_says_so_in_the_opening() {
    let run = failed_run("note-tried-again", TIMEOUT_LINE).await;
    let reading = stuck("timeout", TIMEOUT_LINE, "error", None);
    let again = Ended {
        tried_again: true,
        ..Ended::default()
    };

    let note = failure_note("Developer", &run, again, None, Some(&reading));

    assert!(
        note.starts_with(
            "**Developer's run failed, and failed again when the runner started it once more \
             in the same session:** the run took longer than it was allowed (as Jev reads it, 0.99).\n\n"
        ),
        "{note}"
    );
}
