use super::*;
use std::env;

#[test]
fn a_built_in_value_wins_over_the_variable() {
    assert_eq!(
        built_or(Some("0.4.0"), Some("9.9.9".into())).as_deref(),
        Some("0.4.0")
    );
}

#[test]
fn the_variable_is_used_only_when_nothing_was_built_in() {
    assert_eq!(
        built_or(None, Some("0.5.1".into())).as_deref(),
        Some("0.5.1")
    );
    assert_eq!(
        built_or(Some(""), Some("0.5.1".into())).as_deref(),
        Some("0.5.1")
    );
    assert_eq!(
        built_or(Some("  "), Some("0.5.1".into())).as_deref(),
        Some("0.5.1")
    );
}

#[test]
fn an_empty_or_blank_value_is_none() {
    assert_eq!(built_or(None, None), None);
    assert_eq!(built_or(Some(""), Some(String::new())), None);
    assert_eq!(built_or(Some(" "), Some(" \n".into())), None);
}

#[test]
fn a_value_is_trimmed() {
    assert_eq!(built_or(Some(" 0.4.0\n"), None).as_deref(), Some("0.4.0"));
    assert_eq!(
        built_or(None, Some(" key \n".into())).as_deref(),
        Some("key")
    );
}

/// A tag is `v0.4.0`; the release it names is `0.4.0`.
#[test]
fn the_version_drops_one_leading_v() {
    assert_eq!(without_v(Some("v0.4.0".into())).as_deref(), Some("0.4.0"));
    assert_eq!(without_v(Some("0.4.0".into())).as_deref(), Some("0.4.0"));
    assert_eq!(without_v(Some("vv1.0".into())).as_deref(), Some("v1.0"));
    assert_eq!(without_v(None), None);
}

#[test]
fn a_test_build_has_no_version_built_in_and_reads_the_variable() {
    // Nothing sets HULAHOOP_VERSION when the suite is built, so the value
    // comes from the development variable, or there is none.
    let variable = env::var("HULAHOOP_DEV_VERSION")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(|value| value.strip_prefix('v').unwrap_or(&value).to_string());
    assert_eq!(version(), variable);
}

#[test]
fn a_higher_minor_is_newer_even_with_more_digits() {
    assert_eq!(newer("0.10.0", "0.9.0"), Some(true));
    assert_eq!(newer("0.9.0", "0.10.0"), Some(false));
}

#[test]
fn an_equal_release_is_not_newer() {
    assert_eq!(newer("0.5.0", "0.5.0"), Some(false));
    assert_eq!(newer("0.5", "0.5.0"), Some(false));
    assert_eq!(newer("0.5.0", "0.5"), Some(false));
    assert_eq!(newer("1.2.3.4", "1.2.3.3"), Some(true));
    assert_eq!(newer("0.5.1", "0.5"), Some(true));
}

#[test]
fn a_release_not_of_two_to_four_numbers_gives_none() {
    for odd in [
        "0.5.0-rc1",
        "v0.5.0",
        "1",
        "1.2.3.4.5",
        "1..2",
        "+1.2",
        "1.+2",
        "",
        "1.2.",
        "1.2.99999999999999999999999",
    ] {
        assert_eq!(newer(odd, "0.5.0"), None, "latest {odd:?}");
        assert_eq!(newer("0.5.0", odd), None, "installed {odd:?}");
    }
}
