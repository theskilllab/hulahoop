//! The sentences and commands of the prerequisites, in one place, so the
//! install, `doctor` and docs/UBUNTU.md say the same thing.

use super::Need;
use std::path::Path;

/// Where the narrow way's AppArmor profile goes.
pub const PROFILE_FILE: &str = "/etc/apparmor.d/hulahoop-bwrap";
/// The profile's name, and the name it is staged under.
pub const PROFILE_NAME: &str = "hulahoop-bwrap";
/// Where the wide way's setting is kept across restarts.
pub const SYSCTL_FILE: &str = "/etc/sysctl.d/60-hulahoop-userns.conf";
/// The name the wide way's file is staged under.
pub const SYSCTL_NAME: &str = "60-hulahoop-userns.conf";
/// The wide way's setting.
pub const SETTING_OFF: &str = "kernel.apparmor_restrict_unprivileged_userns=0";

/// What is missing.
pub fn what(need: Need) -> &'static str {
    match need {
        Need::Git => "git is not installed.",
        Need::Bubblewrap => "bubblewrap is not installed.",
        Need::SandboxStart => "This machine does not let bubblewrap start a sandbox.",
    }
}

/// Why Hulahoop needs it, for a person who does not know the term.
pub fn why(need: Need) -> &'static str {
    match need {
        Need::Git => "Hulahoop fetches your repositories and pushes each task's branch with git.",
        Need::Bubblewrap => {
            "Every agent run happens inside a sandbox, so an agent can touch only the files of its own task. bubblewrap (the bwrap program) is what builds that sandbox."
        }
        Need::SandboxStart => {
            "The sandbox is built from a Linux feature called user namespaces, which lets an ordinary program give what it starts a private view of the machine. Ubuntu 23.10 and later refuse that to any program without an AppArmor profile that allows it."
        }
    }
}

/// What will not work until it is in place.
pub fn without(need: Need) -> &'static str {
    match need {
        Need::Git => "Until it is installed, no repository can be added and no run can start.",
        Need::Bubblewrap => "Until it is installed, no run can start.",
        Need::SandboxStart => "Until a sandbox can start, no run can start.",
    }
}

/// The Debian package that provides a need, if it is one.
pub fn package(need: Need) -> Option<&'static str> {
    match need {
        Need::Git => Some("git"),
        Need::Bubblewrap => Some("bubblewrap"),
        Need::SandboxStart => None,
    }
}

/// The AppArmor profile that lets `bwrap` create user namespaces.
pub fn profile(bwrap: &Path) -> String {
    format!(
        "# Written by `hulahoop install`. Lets bubblewrap create the user namespaces\n\
         # Hulahoop's sandbox is built from. Remove this file to undo it.\n\
         abi <abi/4.0>,\n\
         include <tunables/global>\n\
         \n\
         profile {PROFILE_NAME} {} flags=(unconfined) {{\n  userns,\n}}\n",
        bwrap.display()
    )
}

/// The one command that installs the missing packages.
pub fn packages(missing: &[Need]) -> Vec<String> {
    let mut argv = words(&["apt-get", "install", "-y"]);
    argv.extend(
        missing
            .iter()
            .filter_map(|need| package(*need))
            .map(String::from),
    );
    argv
}

/// Copies the staged profile in place and loads it.
pub fn narrow(staged: &Path) -> Vec<Vec<String>> {
    vec![
        copy(staged, PROFILE_FILE),
        words(&["apparmor_parser", "-r", PROFILE_FILE]),
    ]
}

/// Takes the profile back.
pub fn narrow_undo() -> Vec<Vec<String>> {
    vec![
        words(&["apparmor_parser", "-R", PROFILE_FILE]),
        words(&["rm", "-f", PROFILE_FILE]),
    ]
}

/// Copies the staged setting in place and applies it now.
pub fn wide(staged: &Path) -> Vec<Vec<String>> {
    vec![
        copy(staged, SYSCTL_FILE),
        words(&["sysctl", "-w", SETTING_OFF]),
    ]
}

/// The narrow way's offer: what it opens, what it writes and how to undo it.
pub fn narrow_offer(bwrap: &Path, profile_text: &str) -> String {
    format!(
        "Allow bubblewrap only (recommended).\n\
         {} may create user namespaces. bubblewrap is a general tool, so another program on this machine could run it to the same effect. Ubuntu's protection stays on for every other program.\n\
         It writes {PROFILE_FILE}:\n\n{profile_text}\n\
         It is loaded now and at every start.\n\
         To undo it: sudo apparmor_parser -R {PROFILE_FILE} then sudo rm {PROFILE_FILE}",
        bwrap.display()
    )
}

/// The wide way's offer: what it opens, what it writes and how to undo it.
pub fn wide_offer() -> String {
    format!(
        "Switch the protection off for the whole machine.\n\
         Every program on this machine may create user namespaces, as on Ubuntu before 23.10 and on Debian.\n\
         It writes {SYSCTL_FILE}, which keeps the setting across restarts.\n\
         To undo it: sudo rm {SYSCTL_FILE} then sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=1"
    )
}

/// Said by `install` when a question could not be asked.
pub const NO_TERMINAL: &str = "Nothing was changed: there is no terminal to ask on. Pass --install-packages and --sandbox narrow|wide to answer ahead, or --prerequisites-by-hand to do it yourself.";

/// Said when the sandbox cannot be probed for lack of bubblewrap.
pub const UNCHECKED: &str = "Whether this machine lets a sandbox start cannot be checked until bubblewrap is installed; run `hulahoop install` again then.";

/// Said when `apt-get install` failed.
pub const APT_FAILED: &str = "That command failed. If apt cannot find the package, run `sudo apt-get update` and then `hulahoop install` again.";

/// Said for packages on a distribution without `apt-get`.
pub const UNKNOWN_DISTRIBUTION: &str = "This distribution is not one the install knows the package command of, so it runs none: install the package with this distribution's own package manager, then run `hulahoop install` again.";

fn copy(staged: &Path, target: &str) -> Vec<String> {
    vec![
        "install".into(),
        "-D".into(),
        "-m".into(),
        "0644".into(),
        staged.display().to_string(),
        target.into(),
    ]
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}
