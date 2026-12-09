use super::*;
use crate::prerequisites::explain::{profile, what, why, without};
use std::path::Path;

#[test]
fn each_need_has_the_texts_the_task_fixes() {
    let cases = [
        (Need::Git, GIT_WHAT, GIT_WHY, GIT_WITHOUT),
        (Need::Bubblewrap, BWRAP_WHAT, BWRAP_WHY, BWRAP_WITHOUT),
        (
            Need::SandboxStart,
            SANDBOX_WHAT,
            SANDBOX_WHY,
            SANDBOX_WITHOUT,
        ),
    ];
    for (need, what_text, why_text, without_text) in cases {
        assert_eq!(what(need), what_text);
        assert_eq!(why(need), why_text);
        assert_eq!(without(need), without_text);
    }
}

#[test]
fn the_profile_names_the_path_it_is_given_and_allows_user_namespaces() {
    let text = profile(Path::new("/opt/tools/bin/bwrap"));
    assert!(
        text.contains("profile hulahoop-bwrap /opt/tools/bin/bwrap flags=(unconfined) {"),
        "{text}"
    );
    assert!(text.contains("userns,"), "{text}");
    assert!(text.contains("abi <abi/4.0>,"), "{text}");
    assert!(text.contains("include <tunables/global>"), "{text}");
}
