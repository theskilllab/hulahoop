use super::*;
use IssueEvent as E;
use IssueStatus as S;

/// `name_commit` stores a title cleaned of markdown and cut at a word.
#[test]
fn a_named_commit_title_is_cleaned_and_cut_at_a_word() {
    assert_eq!(
        clean_commit_subject("  `Add project colours and the settings dialog` ").as_deref(),
        Some("Add project colours and the settings dialog")
    );
    assert_eq!(
        clean_commit_subject("**\"Quoted\"**").as_deref(),
        Some("Quoted")
    );
    assert_eq!(clean_commit_subject("   "), None);
    assert_eq!(clean_commit_subject(" `` "), None);
    let long = "Refuse to unlink a repository that has run history ".repeat(3);
    let subject = clean_commit_subject(&long).unwrap();
    assert!(subject.chars().count() <= COMMIT_SUBJECT_MAX);
    let rest = long.split_once(subject.as_str()).unwrap().1;
    assert!(rest.starts_with(' '), "cut mid-word: {subject}");
}

#[test]
fn a_patch_is_capped_at_a_file_boundary() {
    let one = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n";
    let two = "diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-c\n+d\n";
    let patch = format!("{one}{two}");
    assert_eq!(cap_patch(&patch, patch.len()), patch);
    // Anything short of both files is the first file, whole.
    assert_eq!(cap_patch(&patch, patch.len() - 1), one);
    assert_eq!(cap_patch(&patch, one.len()), one);
    // A first file too big on its own is cut at a line.
    assert_eq!(cap_patch(one, 20), "diff --git a/a b/a\n");
    assert_eq!(cap_patch(one, 3), "");
    // Never inside a character.
    assert_eq!(cap_patch("é\né\n", 4), "é\n");
}

#[test]
fn the_team_only_works_forward() {
    assert_eq!(next(S::Todo, &E::Start).unwrap(), S::InProgress);
    assert_eq!(next(S::InProgress, &E::Submit).unwrap(), S::InReview);
    assert_eq!(next(S::InReview, &E::Merge).unwrap(), S::Done);
    // No shortcut from the queue straight to review.
    assert!(next(S::Todo, &E::Submit).is_err());
    assert!(next(S::Backlog, &E::Start).is_err());
}

#[test]
fn backlog_is_the_human_line() {
    assert_eq!(next(S::Backlog, &E::Plan).unwrap(), S::Todo);
    assert_eq!(next(S::Todo, &E::Unplan).unwrap(), S::Backlog);
}

#[test]
fn review_can_send_work_back() {
    assert_eq!(
        next(S::InReview, &E::RequestChanges).unwrap(),
        S::InProgress
    );
}

#[test]
fn blocked_and_resumed_from_every_working_state() {
    for status in [S::Todo, S::InProgress, S::InReview] {
        assert_eq!(next(status, &E::Blocked).unwrap(), S::Blocked);
        assert_eq!(resume_to(Some(status)), Some(status));
    }
    assert_eq!(next(S::Blocked, &E::Resume).unwrap(), S::InProgress);
}

#[test]
fn terminal_states_need_reopening() {
    for status in [S::Done, S::Cancelled] {
        assert_eq!(
            next(status, &E::Abandon),
            Err(TransitionError::Terminal { from: status })
        );
        assert_eq!(next(status, &E::Reopen).unwrap(), S::Todo);
    }
}

#[test]
fn abandoning_ends_a_live_task() {
    assert_eq!(next(S::InProgress, &E::Abandon).unwrap(), S::Cancelled);
    assert_eq!(next(S::InProgress, &E::CancelRun).unwrap(), S::InProgress);
}

#[test]
fn the_board_shows_six_columns() {
    assert_eq!(IssueStatus::board().len(), 6);
    assert!(IssueStatus::board().contains(&S::Blocked));
    assert!(!IssueStatus::board().contains(&S::Cancelled));
}
