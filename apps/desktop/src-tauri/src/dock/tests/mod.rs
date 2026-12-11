use super::badge;

// The Dock draws nothing for `None`; a zero would otherwise show as "0".
#[test]
fn zero_clears_the_badge() {
    assert_eq!(badge(0), None);
}

#[test]
fn a_count_is_shown_as_it_is() {
    assert_eq!(badge(1), Some(1));
}

// The "99+" cap is the sidebar's; the Dock sizes its own label.
#[test]
fn a_large_count_is_not_capped() {
    assert_eq!(badge(250), Some(250));
}
