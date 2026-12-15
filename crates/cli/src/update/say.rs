//! Every line and refusal of `hulahoop update`, so the flow and its tests
//! name the same text.

use crate::update::server::Active;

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

/// An argument `hulahoop update` does not take.
pub fn unknown_argument(argument: &str) -> String {
    format!("unknown argument {argument}")
}

/// The refusal while something is active and `--wait` was not given.
pub const NOTHING_INSTALLED: &str =
    "Nothing was installed. Run hulahoop update --wait to update when it ends.";

/// Why a live server that `hulahoop up` did not start is not updated: only
/// `up` restarts itself as the new binary.
pub const NOT_UP: &str =
    "a server is running that hulahoop up did not start; stop it, then run hulahoop update again";

/// Why a binary in a directory that cannot be written is not updated.
pub fn not_writable(dir: &str) -> String {
    format!(
        "{dir} cannot be written, so the hulahoop in it cannot be replaced. Nothing was installed."
    )
}

/// An unpacked binary replaced while nothing ran.
pub fn in_place(version: &str) -> String {
    format!("Hulahoop {version} is in place. Start it with hulahoop up.")
}

/// The first sentence when an unpacked update is put back: whether the new
/// version was in place and did not answer, or never got in place.
pub fn unpacked_first(latest: &str, swapped: bool) -> String {
    if swapped {
        format!("Hulahoop {latest} did not answer within 60s.")
    } else {
        format!("Hulahoop {latest} could not be put in place.")
    }
}

/// The unpacked files could not be put back.
pub fn unpacked_put_back_failed(first: &str, installed: &str, previous: &str) -> String {
    format!("{first} Putting {installed} back failed: rename {previous} to hulahoop by hand.")
}

/// The unpacked files are back and no `up` runs them.
pub fn unpacked_back(first: &str, installed: &str) -> String {
    format!("{first} {installed} is back in place. Start it with hulahoop up.")
}

/// The unpacked files are back and `up` answers with them.
pub fn unpacked_back_running(first: &str, installed: &str) -> String {
    format!("{first} {installed} is back in place and running.")
}

/// The unpacked files are back, and the restarted `up` does not answer.
pub fn unpacked_back_silent(first: &str, installed: &str) -> String {
    format!("{first} {installed} is back in place, but it has not answered either; look at the terminal hulahoop up runs in.")
}

/// The wait when the server refuses the hold and names nothing active.
pub const WAITING_FOR_HOLD: &str = "Waiting for the server to give the hold.";

/// Why the fetched release is not the one that was checked.
pub const RELEASE_CHANGED: &str = "the release changed while updating; run hulahoop update again";

/// The refusal when the new version runs but its install reported unmet needs.
pub const UNMET: &str = "the update is in place, with unmet needs";

/// The journal a person reads when the new version does not answer.
const JOURNAL: &str = "See journalctl -u hulahoop.service.";

/// What an active entry is called in a sentence.
pub fn name(active: &Active) -> String {
    match active {
        Active::Run { task, .. } if task.is_empty() => "a run of a deleted task".to_string(),
        Active::Run { task, title, .. } => format!("{task} \"{title}\""),
        Active::Job {
            job,
            task: Some(task),
        } => format!("a {job} job for {task}"),
        Active::Job { job, task: None } => format!("a {job} job"),
    }
}

/// The line that says an entry is running.
pub fn running_line(active: &Active) -> String {
    match active {
        Active::Run { task, agent, .. } if !task.is_empty() => {
            format!("{} is running ({agent}).", name(active))
        }
        _ => format!("{} is running.", name(active)),
    }
}

/// The wait for the entry named `name`.
pub fn waiting(name: &str) -> String {
    format!("Waiting for {name} to end.")
}

/// Said just before the swap.
pub fn installing(version: &str) -> String {
    format!("Installing Hulahoop {version}.")
}

/// The update is done and confirmed.
pub fn running(version: &str) -> String {
    format!("Hulahoop {version} is running.")
}

/// The new version answers, but its install reported unmet needs.
pub fn unmet_needs(version: &str) -> String {
    format!("Hulahoop {version} is installed and running, but hulahoop install reported needs of a run that are not met; see above.")
}

/// The new version did not answer and the old one is back.
pub fn put_back(latest: &str, installed: &str) -> String {
    format!("Hulahoop {latest} did not answer within 60s. {installed} is back in place. {JOURNAL}")
}

/// The new version did not answer and putting the old one back failed too.
pub fn put_back_failed(latest: &str, installed: &str, previous: &str) -> String {
    format!("Hulahoop {latest} did not answer within 60s, and putting {installed} back failed: run {previous}/hulahoop install. {JOURNAL}")
}
