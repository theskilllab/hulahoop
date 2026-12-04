use super::{chosen, default_name};

#[test]
fn the_default_is_the_key_and_the_title() {
    assert_eq!(
        default_name("HUL-95", "Task panel: remove the Repository line"),
        "hul-95-task-panel-remove-the-repository-line"
    );
}

#[test]
fn a_long_title_is_cut_at_a_word() {
    let name = default_name(
        "HUL-7",
        "An answer resumes a status where it stopped; agents are not asked twice",
    );
    assert_eq!(
        name,
        "hul-7-an-answer-resumes-a-status-where-it-stopped-agents"
    );
}

#[test]
fn a_title_with_no_letters_leaves_the_key() {
    assert_eq!(default_name("HUL-3", "???"), "hul-3");
    assert_eq!(default_name("HUL-3", "Zażółć"), "hul-3-za");
}

#[test]
fn one_very_long_word_is_cut() {
    let name = default_name("K-1", &"x".repeat(80));
    assert_eq!(name, format!("k-1-{}", "x".repeat(50)));
}

#[test]
fn a_chosen_name_is_kept_as_written() {
    assert_eq!(
        chosen(" feat/HUL-95-repository-line ").unwrap(),
        "feat/HUL-95-repository-line"
    );
    assert_eq!(chosen("release/1.2.x").unwrap(), "release/1.2.x");
}

#[test]
fn a_name_git_or_a_shell_would_trip_on_is_refused() {
    for bad in [
        "",
        "  ",
        "feat/a b",
        "feat/a~1",
        "feat:a",
        "a..b",
        "/feat/a",
        "feat/a/",
        "feat//a",
        ".hidden",
        "feat/.a",
        "-flag",
        "feat/a.lock",
        "feat/a.",
        "HEAD",
        "naïve",
    ] {
        assert!(chosen(bad).is_err(), "`{bad}` should be refused");
    }
    assert!(chosen(&"a".repeat(101)).is_err());
}
