//! Done when 7: docs/UBUNTU.md gives the same reasons as the install.

use super::*;

fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_ubuntu_page_gives_each_reason_word_for_word() {
    let page = collapsed(include_str!("../../../../../docs/UBUNTU.md"));
    for why in [GIT_WHY, BWRAP_WHY, SANDBOX_WHY] {
        assert!(page.contains(why), "docs/UBUNTU.md lacks: {why}");
    }
}

#[test]
fn the_ubuntu_page_names_the_profile_and_the_flags() {
    let page = include_str!("../../../../../docs/UBUNTU.md");
    for needle in [
        PROFILE_FILE,
        "--install-packages",
        "--sandbox",
        "--prerequisites-by-hand",
    ] {
        assert!(page.contains(needle), "docs/UBUNTU.md lacks {needle}");
    }
}
