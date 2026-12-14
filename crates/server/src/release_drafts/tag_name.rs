//! What a release's version may be: a tag name GitHub and git accept.

/// The longest version a release takes.
const LONGEST: usize = 100;

/// Whether `version` (already trimmed) can be a tag name.
pub(super) fn is_tag_name(version: &str) -> bool {
    (1..=LONGEST).contains(&version.len())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/+-".contains(&b))
        && !version.starts_with(['-', '.', '/'])
        && !version.contains("..")
        && !version.ends_with(['/', '.'])
        && !version.ends_with(".lock")
}

/// Whether the version has a suffix, a `-` directly after a digit, which
/// makes it a pre-release by default (`v0.2.0-rc1`, not `app-v1.2.0`).
pub(super) fn has_suffix(version: &str) -> bool {
    version
        .as_bytes()
        .windows(2)
        .any(|pair| pair[0].is_ascii_digit() && pair[1] == b'-')
}
