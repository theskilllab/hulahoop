//! Every line and refusal of `hulahoop update`, so the flow and its tests
//! name the same text.

/// Why the app's server is refused.
pub const APP: &str = "this is the server inside the Hulahoop app; the app updates it";

/// The first nix line.
pub const NIX_BUILT: &str =
    "Hulahoop here was built by nix from source, so it has no release number.";

/// The last nix line.
pub const NIX_HOW: &str =
    "To update, update the flake input and rebuild: nix flake update hulahoop";

/// Why a nix build is not updated.
pub const NIX_REFUSED: &str = "hulahoop update replaces nothing that nix built";

/// Why a development build is not updated.
pub const DEVELOPMENT: &str = "this is a development build with no release number; hulahoop update --check shows the latest release";

/// Why a build without a key is not updated.
pub const NO_KEY: &str = "this build has no update key, so it cannot verify a release; use the install script (docs/UBUNTU.md)";

/// What `installed:` says of a development build.
pub const DEVELOPMENT_BUILD: &str = "a development build";

/// The two flags together.
pub const CHECK_WITH_WAIT: &str = "--wait goes with hulahoop update, not with --check";

/// Marks a release read without a key to check it against.
const NOT_VERIFIED: &str = " (not verified: this build has no update key)";

/// The mark for a release, empty when its signature was checked.
fn mark(verified: bool) -> &'static str {
    if verified {
        ""
    } else {
        NOT_VERIFIED
    }
}

/// The nix line naming the latest release.
pub fn nix_latest(version: &str, verified: bool) -> String {
    format!("latest release: {version}{}", mark(verified))
}

/// The nix line when the latest release could not be read.
pub fn nix_unread(reason: &str) -> String {
    format!("latest release: could not be read ({reason})")
}

/// The installed release.
pub fn installed(version: &str) -> String {
    format!("installed: {version}")
}

/// The latest release, aligned under `installed:`.
pub fn latest(version: &str, verified: bool) -> String {
    format!("latest:    {version}{}", mark(verified))
}

/// Why two versions cannot be compared.
pub fn not_numbers(latest: &str, installed: &str) -> String {
    format!(
        "the release's VERSION is {latest:?} and the installed one is {installed:?}; both must be release numbers. Nothing was installed."
    )
}

/// The installed release is the latest.
pub fn is_latest(version: &str) -> String {
    format!("Hulahoop {version} is the latest release.")
}

/// The installed release is above the latest.
pub fn is_newer(installed: &str) -> String {
    format!("Hulahoop {installed} is newer than the latest release.")
}

/// A newer release, for `--check`.
pub fn available(version: &str) -> String {
    format!("Hulahoop {version} is available. Run hulahoop update to install it.")
}

/// A newer release this build cannot install yet.
pub fn cannot_install(version: &str) -> String {
    format!("Hulahoop {version} is available, but this build cannot install it yet; use the install script (docs/UBUNTU.md)")
}

/// An argument `hulahoop update` does not take.
pub fn unknown_argument(argument: &str) -> String {
    format!("unknown argument {argument}")
}
