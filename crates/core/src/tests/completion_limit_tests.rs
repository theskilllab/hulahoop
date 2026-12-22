use super::*;

#[test]
fn the_body_limit_leaves_room_over_the_trimmed_worst_case() {
    let paths = COMPLETION_PATHS_LIMIT * 1024;
    let worst = COMPLETION_DIFF_LIMIT + COMPLETION_PLAN_LIMIT + 4 * COMPLETION_TEXT_LIMIT + paths;
    assert!(COMPLETION_BODY_LIMIT >= 2 * worst, "JSON escaping fits");
    const { assert!(COMPLETION_BODY_LIMIT > 2 * 1024 * 1024) };
}

#[test]
fn text_within_the_limit_is_untouched() {
    assert_eq!(trim_text("abc", 3), "abc");
    assert_eq!(trim_tail("abc", 3), "abc");
    assert_eq!(trim_text("", 3), "");
}

#[test]
fn head_trim_keeps_the_start_and_says_what_was_dropped() {
    let text = "a".repeat(100) + "END";
    let out = trim_text(&text, 50);
    assert!(out.starts_with(&"a".repeat(50)));
    assert!(!out.contains("END"));
    assert!(out.contains("dropped"), "{out}");
    assert_eq!(out.len(), 50 + "\n\n[… 53 bytes dropped]".len());
}

#[test]
fn tail_trim_keeps_the_end_and_says_what_was_dropped() {
    let text = "START".to_string() + &"a".repeat(100);
    let out = trim_tail(&text, 50);
    assert!(out.ends_with(&"a".repeat(50)));
    assert!(!out.contains("START"));
    assert!(out.contains("dropped"), "{out}");
}

#[test]
fn a_cut_never_splits_a_multibyte_character() {
    let text = "é".repeat(100);
    for limit in [1, 2, 3, 51] {
        let _ = trim_text(&text, limit);
        let _ = trim_tail(&text, limit);
    }
    let out = trim_text(&text, 51);
    assert!(out.starts_with(&"é".repeat(25)));
}
