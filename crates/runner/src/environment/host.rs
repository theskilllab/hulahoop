//! The host's own tools: commands run directly, with the service's PATH.

use super::{Environment, Footprint, Requirement};
use crate::sandbox::Confinement;
use anyhow::Result;
use hulahoop_core::environment::HOST;
use std::path::Path;

/// The tools already on the machine. Every tree can use it.
pub struct Host;

impl Environment for Host {
    fn name(&self) -> &'static str {
        HOST.name
    }

    fn used_by(&self, _dir: &Path) -> bool {
        true
    }

    fn enter(&self, _checkout: &Path) -> Result<()> {
        Ok(())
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
