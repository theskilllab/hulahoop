//! The host's own tools: commands run directly, with the service's PATH and
//! the tool folders the repository records.

mod refused;

use super::{Environment, Footprint, Machine, Requirement, Tools};
use crate::sandbox::Confinement;
use anyhow::Result;
use hulahoop_core::environment::HOST;
use refused::Accepted;
use std::env;
use std::path::{Path, PathBuf};

/// The tools already on the machine. Every tree can use it.
pub struct Host;

/// The host with what a repository records: the folders a run may read, and
/// the variables that point into the repository's cache.
struct Equipped {
    folders: Vec<Accepted>,
    cache_variables: Vec<String>,
}

impl Environment for Host {
    fn name(&self) -> &'static str {
        HOST.name
    }

    fn used_by(&self, _dir: &Path) -> bool {
        true
    }

    fn with_tools(&self, tools: &Tools, machine: &Machine) -> Result<Box<dyn Environment>> {
        let folders = tools
            .folders
            .iter()
            .map(|folder| refused::check(folder, machine))
            .collect::<Result<_>>()?;
        Ok(Box::new(Equipped {
            folders,
            cache_variables: tools.cache_variables.clone(),
        }))
    }

    fn enter(&self, _checkout: &Path) -> Result<()> {
        Ok(())
    }

    fn own_files(&self) -> &'static [&'static str] {
        &[]
    }

    fn trust(&self, _dir: &Path, _confine: Option<&Confinement>) {}

    fn argv(&self, command: &[&str]) -> Vec<String> {
        command.iter().map(|part| part.to_string()).collect()
    }

    fn tool_path(&self, _dir: &Path, _confine: Option<&Confinement>) -> Option<String> {
        None
    }

    fn defining_files(&self) -> &'static [&'static str] {
        &[]
    }

    fn requirements(&self) -> &'static [Requirement] {
        &[]
    }

    fn footprint(&self) -> Footprint {
        Footprint::default()
    }

    fn machine_variables(&self, _data_dir: &Path) -> Vec<(String, String)> {
        Vec::new()
    }
}

impl Environment for Equipped {
    fn name(&self) -> &'static str {
        Host.name()
    }

    fn used_by(&self, dir: &Path) -> bool {
        Host.used_by(dir)
    }

    fn with_tools(&self, tools: &Tools, machine: &Machine) -> Result<Box<dyn Environment>> {
        Host.with_tools(tools, machine)
    }

    fn enter(&self, checkout: &Path) -> Result<()> {
        Host.enter(checkout)
    }

    fn own_files(&self) -> &'static [&'static str] {
        Host.own_files()
    }

    fn trust(&self, dir: &Path, confine: Option<&Confinement>) {
        Host.trust(dir, confine)
    }

    fn argv(&self, command: &[&str]) -> Vec<String> {
        Host.argv(command)
    }

    /// The recorded entries, in order, ahead of the runner's own PATH.
    fn tool_path(&self, _dir: &Path, _confine: Option<&Confinement>) -> Option<String> {
        let entries: Vec<PathBuf> = self
            .folders
            .iter()
            .flat_map(|folder| folder.on_path.iter().cloned())
            .collect();
        if entries.is_empty() {
            return None;
        }
        let entries = env::join_paths(entries).ok()?;
        let own = env::var("PATH").unwrap_or_default();
        Some(format!("{}:{own}", entries.to_string_lossy()))
    }

    fn defining_files(&self) -> &'static [&'static str] {
        Host.defining_files()
    }

    fn requirements(&self) -> &'static [Requirement] {
        Host.requirements()
    }

    fn footprint(&self) -> Footprint {
        Footprint {
            read_dirs: self
                .folders
                .iter()
                .map(|folder| folder.folder.clone())
                .collect(),
            cache_variables: self.cache_variables.clone(),
            ..Host.footprint()
        }
    }

    fn machine_variables(&self, data_dir: &Path) -> Vec<(String, String)> {
        Host.machine_variables(data_dir)
    }
}
