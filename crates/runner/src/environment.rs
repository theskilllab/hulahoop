//! How a run gets a repository's tools: one interface, with the nix flake
//! and the host's own tools behind it.
//!
//! The runner never names a tool of an environment outside this module. It
//! asks the environment a repository records (or the one detected at its
//! checkout) to trust a tree, to give the PATH its tools are on, and to turn a
//! command into the argv that runs it inside.

mod flake;
mod host;

use crate::sandbox::Confinement;
use anyhow::{bail, Result};
use std::path::Path;

pub use flake::Flake;
pub use host::Host;

/// How a run gets a repository's tools.
pub trait Environment: Send + Sync {
    /// The name a repository records: "flake", "host".
    fn name(&self) -> &'static str;

    /// Whether the tree at `dir` uses this environment.
    fn used_by(&self, dir: &Path) -> bool;

    /// Makes a fresh checkout enterable.
    fn enter(&self, checkout: &Path) -> Result<()>;

    /// Lets commands run in `dir`, into the confinement's data home when
    /// there is one, else into the shared one.
    fn trust(&self, dir: &Path, confine: Option<&Confinement>);

    /// `command` as the argv that runs it inside the environment, from the
    /// tree's root.
    fn argv(&self, command: &[&str]) -> Vec<String>;

    /// The PATH its tools are on in `dir`, or `None` when it adds nothing to
    /// the service's.
    fn tool_path(&self, dir: &Path, confine: Option<&Confinement>) -> Option<String>;

    /// The files that define it, so a run that changes one is flagged.
    fn defining_files(&self) -> &'static [&'static str];

    /// The programs the machine needs for it, for `doctor`.
    fn requirements(&self) -> &'static [Requirement];

    /// Where it keeps things on the machine.
    fn footprint(&self) -> Footprint;

    /// Variables a process outside the sandbox needs to use it.
    fn machine_variables(&self, data_dir: &Path) -> Vec<(String, String)>;
}

/// A program the machine needs for an environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requirement {
    /// The program, looked up on the PATH.
    pub program: &'static str,
    /// The arguments that make it print its version.
    pub version_args: &'static [&'static str],
    /// Why it is needed, said when it is missing.
    pub why: &'static str,
}

/// Where an environment keeps things on the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Footprint {
    /// Directories under the data directory no agent may reach.
    pub data_dirs: &'static [&'static str],
    /// Directories under the person's home copied into a run's home.
    pub home_config: &'static [&'static str],
    /// Variables passed through into the sandbox.
    pub pass_through: &'static [&'static str],
    /// Its own programs, made readable in every sandbox.
    pub programs: &'static [&'static str],
}

static FLAKE: Flake = Flake;
static HOST: Host = Host;

/// Every environment, in the order detection tries them. The host is always
/// possible, so it is last.
pub fn all() -> [&'static dyn Environment; 2] {
    [&FLAKE, &HOST]
}

/// The host's own tools: what a run with no repository uses.
pub fn host() -> &'static dyn Environment {
    &HOST
}

/// The environment a repository records by `name`, if this runner has it.
pub fn named(name: &str) -> Option<&'static dyn Environment> {
    all().into_iter().find(|env| env.name() == name)
}

/// The first environment the tree at `dir` uses.
pub fn detect(dir: &Path) -> &'static dyn Environment {
    all()
        .into_iter()
        .find(|env| env.used_by(dir))
        .unwrap_or(&HOST)
}

/// The environment a run uses: the recorded one, or the one detected at
/// `dir` when none is recorded yet. A recorded name this runner does not
/// have is an error rather than a guess.
pub fn of(recorded: Option<&str>, dir: &Path) -> Result<&'static dyn Environment> {
    match recorded {
        None => Ok(detect(dir)),
        Some(name) => match named(name) {
            Some(env) => Ok(env),
            None => bail!(
                "this repository records the environment `{name}`, which this runner does not have"
            ),
        },
    }
}

/// The variables of every environment, for a process outside the sandbox.
pub fn machine_variables(data_dir: &Path) -> Vec<(String, String)> {
    all()
        .into_iter()
        .flat_map(|env| env.machine_variables(data_dir))
        .collect()
}

/// The footprints of every environment, so the sandbox can apply them all.
pub fn footprints() -> impl Iterator<Item = Footprint> {
    all().into_iter().map(|env| env.footprint())
}

#[cfg(test)]
mod tests;
