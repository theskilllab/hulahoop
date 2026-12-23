//! The reading's suggested action in a failed turn's note: written only where
//! neither Hulahoop's own advice nor the closing Resume sentence says it.

use super::failure_note::{failed_run, stuck, RESUME};
use crate::engine::failed_turn::{failure_note, Ended};
use crate::model::Run;
use hulahoop_core::SETUP_FAILURE_OPENING;

const ERROR: &str = "the agent exited with status 1.";
const RESUME_ACTION: &str = "Resume the task to run the turn again.";
const SIGN_IN_ACTION: &str = "Sign in again in Connectors, then resume.";
const FIX_SETUP_ACTION: &str =
    "Fix the setup command, or what it needs, in the repository's settings, then resume.";
const EDIT_TASK_ACTION: &str = "Edit the task so the next turn is told about this, then resume.";
const WAIT_ACTION: &str = "Wait a few minutes, then resume.";
const EXPIRED_ADVICE: &str = "The agent's sign-in expired and could not be renewed.";
const REFUSED_ADVICE: &str =
    "The agent's login was refused. Check it in Connectors before resuming.";
const QUOTA_ADVICE: &str = "The agent's plan's usage limit or credit is used up.";
const RATE_LIMIT_ADVICE: &str = "The model's provider asked to slow down. Give it a few minutes.";
const WRONG_MODEL_ADVICE: &str = "The agent's model does not exist or is not available";
const SETUP_ADVICE: &str =
    "Fix the repository's setup command in its settings, or what it needs, then resume.";

/// The note for `run` with a reading whose suggested action is `action`.
fn note_with_action(run: &Run, ended: Ended, action: &str) -> String {
    let reading = stuck("other", ERROR, "error", Some(action));
    failure_note("Developer", run, ended, None, Some(&reading))
}

/// `run` with its failure category set.
fn with_category(run: &Run, category: &str) -> Run {
    let mut run = run.clone();
    run.failure_category = Some(category.to_string());
    run
}

/// A run stopped by its setup command, with output after the error's first
/// line when `output` is given.
async fn setup_stop(tag: &str, output: Option<&str>) -> Run {
    let first = format!("{SETUP_FAILURE_OPENING} `just setup` failed with exit code 101.");
    let error = match output {
        Some(output) => format!("{first}\n{output}"),
        None => first,
    };
    let mut run = failed_run(tag, &error).await;
    run.stop_kind = Some("setup".to_string());
    run
}

#[tokio::test]
async fn resume_is_left_to_the_closing_sentence() {
    let run = failed_run("action-resume", ERROR).await;

    let note = note_with_action(&run, Ended::default(), "resume");

    assert!(!note.contains(RESUME_ACTION), "{note}");
    assert!(note.ends_with(RESUME), "{note}");
}

#[tokio::test]
async fn sign_in_again_is_left_out_beside_either_sign_in_advice() {
    let run = failed_run("action-sign-in", ERROR).await;

    let expired = Ended {
        session_expired: true,
        ..Ended::default()
    };
    let note = note_with_action(&run, expired, "sign_in_again");
    assert!(note.contains(EXPIRED_ADVICE), "{note}");
    // The expired advice ends with the action's very words; they stay once.
    assert_eq!(note.matches(SIGN_IN_ACTION).count(), 1, "{note}");

    let note = note_with_action(
        &with_category(&run, "auth"),
        Ended::default(),
        "sign_in_again",
    );
    assert!(note.contains(REFUSED_ADVICE), "{note}");
    assert!(!note.contains("Sign in again in Connectors"), "{note}");

    let note = note_with_action(&run, Ended::default(), "sign_in_again");
    assert!(note.contains(SIGN_IN_ACTION), "{note}");
}

#[tokio::test]
async fn wait_is_left_out_beside_the_quota_and_rate_limit_advice() {
    let run = failed_run("action-wait", ERROR).await;

    for (category, advice) in [("quota", QUOTA_ADVICE), ("rate_limit", RATE_LIMIT_ADVICE)] {
        let note = note_with_action(&with_category(&run, category), Ended::default(), "wait");
        assert!(note.contains(advice), "{category}: {note}");
        assert!(!note.contains(WAIT_ACTION), "{category}: {note}");
    }

    let note = note_with_action(&run, Ended::default(), "wait");
    assert!(note.contains(WAIT_ACTION), "{note}");
}

#[tokio::test]
async fn fix_setup_is_written_when_no_setup_output_is_quoted() {
    let plain = failed_run("action-fix-plain", ERROR).await;
    let note = note_with_action(&plain, Ended::default(), "fix_setup");
    assert!(note.contains(FIX_SETUP_ACTION), "{note}");

    let bare = setup_stop("action-fix-bare", None).await;
    let note = note_with_action(&bare, Ended::default(), "fix_setup");
    assert!(!note.contains("```"), "no output is quoted:\n{note}");
    assert!(note.contains(FIX_SETUP_ACTION), "{note}");
}

#[tokio::test]
async fn edit_task_is_written_beside_every_advice() {
    let plain = failed_run("action-edit", ERROR).await;
    let setup = setup_stop("action-edit-setup", Some("error: lockfile is stale")).await;
    let expired = Ended {
        session_expired: true,
        ..Ended::default()
    };
    let cases = [
        ("setup output", setup, Ended::default(), Some(SETUP_ADVICE)),
        (
            "session expired",
            plain.clone(),
            expired,
            Some(EXPIRED_ADVICE),
        ),
        (
            "auth",
            with_category(&plain, "auth"),
            Ended::default(),
            Some(REFUSED_ADVICE),
        ),
        (
            "quota",
            with_category(&plain, "quota"),
            Ended::default(),
            Some(QUOTA_ADVICE),
        ),
        (
            "rate_limit",
            with_category(&plain, "rate_limit"),
            Ended::default(),
            Some(RATE_LIMIT_ADVICE),
        ),
        (
            "wrong_model",
            with_category(&plain, "wrong_model"),
            Ended::default(),
            Some(WRONG_MODEL_ADVICE),
        ),
        ("none", plain, Ended::default(), None),
    ];

    for (case, run, ended, advice) in cases {
        let note = note_with_action(&run, ended, "edit_task");
        if let Some(advice) = advice {
            assert!(note.contains(advice), "{case}: {note}");
        }
        assert!(note.contains(EDIT_TASK_ACTION), "{case}: {note}");
    }
}
