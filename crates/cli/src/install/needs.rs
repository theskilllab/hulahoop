//! The closing list of what a run still needs: `jj` (from the release) and
//! each prerequisite the guide left unmet.

use crate::prerequisites::explain::{package, what};
use crate::prerequisites::Need;
use std::process::Command;

/// One line per need still unmet, with `path` as the service's PATH. Empty
/// when every need is met.
pub fn unmet(path: &str, prerequisites: &[Need]) -> Vec<String> {
    let mut unmet = Vec::new();
    if !answers(path, "jj", &["--version"]) {
        unmet.push(
            "jj runs: it comes with the release; install it again with the download script"
                .to_string(),
        );
    }
    unmet.extend(prerequisites.iter().map(|need| line(*need)));
    unmet
}

fn line(need: Need) -> String {
    match package(need) {
        Some(package) => format!(
            "{} On Ubuntu or Debian: sudo apt-get install -y {package}",
            what(need)
        ),
        None => format!(
            "{} Run `hulahoop install` again on a terminal, or see docs/UBUNTU.md, \"By hand\".",
            what(need)
        ),
    }
}

fn answers(path: &str, program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .env("PATH", path)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}
