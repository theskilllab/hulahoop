//! What a run needs from a Linux machine that the release does not carry:
//! `git`, bubblewrap and a sandbox that starts. `hulahoop install` guides a
//! person through what is missing and `hulahoop doctor` reports it, with the
//! same explanations.

pub mod doctor;
pub mod explain;
mod guide;
pub mod look;
pub mod machine;

#[cfg(test)]
mod tests;

use anyhow::Result;
use guide::Guide;
use std::path::PathBuf;

/// One thing a run needs from the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// The `git` program.
    Git,
    /// The bubblewrap package, whose `bwrap` builds the sandbox.
    Bubblewrap,
    /// A machine that lets bubblewrap start a sandbox.
    SandboxStart,
}

/// What to answer to the package question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packages {
    /// Ask on the terminal.
    Ask,
    /// `--install-packages`.
    Yes,
    /// `--prerequisites-by-hand`.
    ByHand,
}

/// Which way to let the sandbox start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Ask on the terminal, the narrow way first.
    Ask,
    /// `--sandbox narrow`: the AppArmor profile for bubblewrap only.
    Narrow,
    /// `--sandbox wide`: the machine-wide setting.
    Wide,
    /// `--prerequisites-by-hand`.
    ByHand,
}

/// The answers given ahead by flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answers {
    /// The package question.
    pub packages: Packages,
    /// The sandbox question.
    pub sandbox: Way,
}

impl Default for Answers {
    /// No flag given: every question is asked.
    fn default() -> Answers {
        Answers {
            packages: Packages::Ask,
            sandbox: Way::Ask,
        }
    }
}

/// Whether bubblewrap starts a sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sandbox {
    /// The probe ran and succeeded.
    Starts,
    /// The probe failed with `error`; `restricted` when the kernel setting
    /// that refuses user namespaces reads `1`.
    Refused { error: String, restricted: bool },
    /// No bubblewrap to probe with.
    Unchecked,
}

/// What the machine has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// `git` is on the service's PATH.
    pub git: bool,
    /// The real path of the `bwrap` the runner will run.
    pub bwrap: Option<PathBuf>,
    /// Whether that `bwrap` starts a sandbox.
    pub sandbox: Sandbox,
    /// `apt-get` is on PATH.
    pub apt: bool,
    /// `sudo` is on PATH.
    pub sudo: bool,
    /// Whether the narrow way can be applied, or why not.
    pub narrow: Result<(), &'static str>,
}

/// The machine as the dialogue sees it.
pub trait Host {
    /// Looks at the machine as it is now.
    fn look(&mut self) -> Found;
    /// Asks a `[y/N]` question; `None` when there is no terminal.
    fn ask(&mut self, question: &str) -> Option<bool>;
    /// Prints `sudo <argv>` and runs it; true when it succeeded.
    fn sudo(&mut self, argv: &[String]) -> bool;
    /// Writes a file as the person, to be copied in place by `sudo`.
    fn stage(&mut self, name: &str, text: &str) -> Result<PathBuf>;
    /// Prints text for the person.
    fn say(&mut self, text: &str);
}

/// Explains what is missing, asks, runs what is agreed and proves the
/// sandbox starts. Gives what is still unmet.
pub fn guide(host: &mut dyn Host, answers: &Answers) -> Vec<Need> {
    Guide::new(host, answers).run()
}
