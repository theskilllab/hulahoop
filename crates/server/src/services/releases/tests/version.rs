//! Which tag names are releases (plan D3) and the next version (D8).

use super::*;

#[test]
fn version_tags_of_several_naming_schemes_parse() {
    let cases: [(&str, &str, &[u64], Option<&str>); 6] = [
        ("v0.1.3", "v", &[0, 1, 3], None),
        ("1.2", "", &[1, 2], None),
        ("release-1.2.0", "release-", &[1, 2, 0], None),
        ("mypkg@2.0.0-beta.1", "mypkg@", &[2, 0, 0], Some("beta.1")),
        ("v0.2.0-rc1", "v", &[0, 2, 0], Some("rc1")),
        ("v1.2.3+build.5", "v", &[1, 2, 3], None),
    ];
    for (name, prefix, numbers, pre) in cases {
        let version = TagVersion::parse(name).unwrap_or_else(|| panic!("{name} is a release"));
        assert_eq!(version.prefix, prefix, "{name}");
        assert_eq!(version.numbers, numbers, "{name}");
        assert_eq!(
            version.pre.as_deref().map(|p| p.trim_start_matches('-')),
            pre,
            "{name}"
        );
    }
}

#[test]
fn names_that_are_not_versions_are_not_releases() {
    for name in [
        "latest",
        "v1",
        "nightly-build",
        "nightly",
        "deploy-prod",
        "1.2.3.4.5",
    ] {
        assert_eq!(TagVersion::parse(name), None, "{name} is not a release");
    }
}

#[test]
fn a_pre_release_is_a_suffix_after_the_numbers_not_a_dash_in_the_prefix() {
    assert!(TagVersion::parse("v0.2.0-rc1").unwrap().is_prerelease());
    assert!(TagVersion::parse("mypkg@2.0.0-beta.1")
        .unwrap()
        .is_prerelease());
    assert!(!TagVersion::parse("release-1.2.0").unwrap().is_prerelease());
    assert!(!TagVersion::parse("v0.1.3").unwrap().is_prerelease());
}

#[test]
fn the_next_version_raises_the_last_number_and_keeps_the_prefix() {
    assert_eq!(TagVersion::parse("v0.1.3").unwrap().next(), "v0.1.4");
    assert_eq!(TagVersion::parse("1.9").unwrap().next(), "1.10");
    assert_eq!(
        TagVersion::parse("release-1.2.0").unwrap().next(),
        "release-1.2.1"
    );
}
