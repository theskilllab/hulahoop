//! A nix flake, entered through direnv.

use super::{Environment, Footprint, Machine, Requirement, Tools};
use crate::sandbox::Confinement;
use anyhow::Result;
use hulahoop_core::environment::FLAKE;
use std::fs;
use std::path::Path;
use std::process::Command;

/// A repository whose tools come from its `flake.nix`, entered through an
/// `.envrc` that says `use flake`.
pub struct Flake;

/// Where direnv keeps its allow-list under the data directory.
const ALLOW_LIST_DIR: &str = "direnv";

const REQUIREMENTS: [Requirement; 2] = [
    Requirement {
        program: "nix",
        version_args: &["--version"],
        why: "a repository uses a nix flake for its tools",
    },
    Requirement {
        program: "direnv",
        version_args: &["version"],
        why: "a repository's flake is entered through direnv",
    },
];

impl Environment for Flake {
    fn name(&self) -> &'static str {
        FLAKE.name
    }

    fn used_by(&self, dir: &Path) -> bool {
        dir.join("flake.nix").is_file()
    }

    /// A flake's tools come from the flake alone: what a repository records
    /// for the host is not read.
    fn with_tools(&self, _tools: &Tools, _machine: &Machine) -> Result<Box<dyn Environment>> {
        Ok(Box::new(Flake))
    }

    fn enter(&self, checkout: &Path) -> Result<()> {
        let envrc = checkout.join(".envrc");
        if !envrc.exists() {
            fs::write(&envrc, "use flake\n")?;
        }
        Ok(())
    }

    /// `.direnv` is direnv's layout folder, which `direnv exec .` creates in
    /// the checkout on the first command.
    fn own_files(&self) -> &'static [&'static str] {
        &[".envrc", ".direnv"]
    }

    /// An unallowed `.envrc` makes `direnv exec` refuse to run, and the
    /// checkout is fresh for every run, so the allow has to happen before the
    /// first command. It only hashes the file, so the runner does it itself,
    /// into the allow-list a sandboxed run can see (its own home) or the
    /// shared one when there is none.
    fn trust(&self, dir: &Path, confine: Option<&Confinement>) {
        let mut command = Command::new("direnv");
        command.arg("allow").arg(dir);
        if let Some(confine) = confine {
            let data_home = confine.data_home();
            let _ = fs::create_dir_all(&data_home);
            command.env("XDG_DATA_HOME", data_home);
        }
        let _ = command.output();
    }

    fn argv(&self, command: &[&str]) -> Vec<String> {
        let mut argv: Vec<String> = ["direnv", "exec", "."].map(String::from).to_vec();
        argv.extend(command.iter().map(|part| part.to_string()));
        argv
    }

    /// The dev shell decides what the compiler and the test runner are; the
    /// agent must see the same ones the repository's commands do.
    fn tool_path(&self, dir: &Path, confine: Option<&Confinement>) -> Option<String> {
        let args = ["exec", ".", "sh", "-c", "printf %s \"$PATH\""];
        let mut command = match confine {
            // The tree's `.envrc` is code the agent can have written.
            Some(confine) => confine.command(dir, "direnv", &args).ok()?,
            None => {
                let mut command = Command::new("direnv");
                command.args(args).current_dir(dir);
                command
            }
        };
        let output = command.output().ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&output.stdout).to_string())
    }

    fn defining_files(&self) -> &'static [&'static str] {
        &["flake.nix", "flake.lock", ".envrc"]
    }

    fn requirements(&self) -> &'static [Requirement] {
        &REQUIREMENTS
    }

    fn footprint(&self) -> Footprint {
        Footprint {
            data_dirs: &[ALLOW_LIST_DIR],
            // `nix-direnv` lives in the person's direnv config; without it a
            // run's fresh home would evaluate the flake with no cache.
            home_config: &[".config/direnv"],
            pass_through: &["DIRENV_CONFIG"],
            programs: &["direnv"],
            ..Footprint::default()
        }
    }

    /// direnv keeps its allow-list under XDG_DATA_HOME. An absolute path
    /// shared by every process outside the sandbox is what makes the runner's
    /// `direnv allow` and a later `direnv exec` talk about the same list.
    fn machine_variables(&self, data_dir: &Path) -> Vec<(String, String)> {
        let home = data_dir.join(ALLOW_LIST_DIR);
        let _ = fs::create_dir_all(&home);
        vec![(
            "XDG_DATA_HOME".to_string(),
            home.to_string_lossy().to_string(),
        )]
    }
}
