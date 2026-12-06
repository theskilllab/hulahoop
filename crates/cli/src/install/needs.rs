//! What a run needs from the machine that `hulahoop install` does not install
//! itself: `jj` (from the release), `git` and a working bubblewrap. Each one
//! missing is said with what to run; nothing here changes the machine.

use std::fs;
use std::path::Path;
use std::process::Command;

/// The kernel setting with which Ubuntu 23.10 and later refuse the user
/// namespaces bubblewrap needs.
const USERNS_SETTING: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";

/// Says what to change for each need the machine does not meet, with `path`
/// as the service's PATH. Empty when every need is met.
pub fn unmet(path: &str) -> Vec<String> {
    let mut unmet = Vec::new();
    if !answers(path, "jj", &["--version"]) {
        unmet.push(
            "jj runs: it comes with the release; install it again with the download script"
                .to_string(),
        );
    }
    if !answers(path, "git", &["--version"]) {
        unmet.push(missing_program("git", "git"));
    }
    if let Some(sandbox) = sandbox_need(path, &read_setting()) {
        unmet.push(sandbox);
    }
    unmet
}

/// What to change for the sandbox, or `None` when bubblewrap starts one.
/// `setting` is the content of the user-namespace setting, empty when the
/// kernel has none.
pub fn sandbox_need(path: &str, setting: &str) -> Option<String> {
    let probe = Command::new("bwrap")
        .args(["--ro-bind", "/", "/", "--unshare-pid", "true"])
        .env("PATH", path)
        .output();
    let output = match probe {
        Err(_) => return Some(missing_program("bwrap", "bubblewrap")),
        Ok(output) if output.status.success() => return None,
        Ok(output) => output,
    };
    if setting.trim() == "1" {
        return Some(userns_message());
    }
    Some(format!(
        "bubblewrap starts a sandbox; it failed with: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// The two ways docs/SANDBOX.md gives to allow unprivileged user namespaces.
pub fn userns_message() -> String {
    "user namespaces are allowed, which this machine refuses (docs/SANDBOX.md, \"Known limits\"). \
     The setting is machine-wide: it applies to every program, not only to Hulahoop. \
     Allow them now with\n    \
     sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0\n  \
     and keep that across restarts with\n    \
     echo kernel.apparmor_restrict_unprivileged_userns=0 | sudo tee /etc/sysctl.d/60-hulahoop-userns.conf\n    \
     sudo sysctl --system"
        .to_string()
}

fn missing_program(program: &str, package: &str) -> String {
    format!("{program} is on the service's PATH; on Ubuntu: sudo apt-get install -y {package}")
}

fn answers(path: &str, program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .env("PATH", path)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn read_setting() -> String {
    fs::read_to_string(Path::new(USERNS_SETTING)).unwrap_or_default()
}
