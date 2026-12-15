use crate::release_notes::clean::without_numbers;

fn cleaned(text: &str) -> String {
    without_numbers(text, &["EX".to_string()])
}

#[test]
fn keys_numbers_and_links_go_and_their_brackets_with_them() {
    assert_eq!(cleaned("Search is here (EX-1)."), "Search is here.");
    assert_eq!(
        cleaned("- **Sign-in failed** [EX-2] now works, see #41 or https://github.com/acme/app/pull/41."),
        "- **Sign-in failed** now works, see or."
    );
    assert_eq!(cleaned("Fixed (#7), and EX-12 too"), "Fixed, and too");
}

#[test]
fn what_only_looks_like_a_number_stays() {
    for kept in [
        "Colours such as #a0b1c2 stay.",
        "Version 2 of #123456 stays.",
        "TEX-1 and EX-1a stay.",
        "See https://example.com/docs.",
    ] {
        assert_eq!(cleaned(kept), kept.trim());
    }
}

#[test]
fn one_fence_around_the_whole_answer_is_removed() {
    assert_eq!(
        cleaned("```markdown\n# Notes\n\nText.\n```"),
        "# Notes\n\nText."
    );
    assert_eq!(cleaned("Text with `code`."), "Text with `code`.");
}
