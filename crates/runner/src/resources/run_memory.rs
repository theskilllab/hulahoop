//! A run's memory as its control group sees it: keeping every process of the
//! run in the group, what the run holds and its largest process.

use super::{Meter, ProcessUse};
use hulahoop_core::StopKind;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::process::Command;

/// Whether a completion's `stop_kind` says the memory guard stopped the run.
pub(super) fn is_memory_stop(kind: Option<&Value>) -> bool {
    let kind = kind.and_then(Value::as_str).and_then(StopKind::parse);
    matches!(
        kind,
        Some(StopKind::MemoryQueued | StopKind::MemoryLone | StopKind::OverAllowance)
    )
}

impl Meter {
    /// Makes `command` start inside the run's control group, when it has one.
    pub fn enter_group(&self, command: &mut Command) {
        if let Some(group) = &self.usage().group {
            group.enter_on_spawn(command);
        }
    }

    /// Moves each of `processes` that `in_group` does not list into the
    /// run's group: one born before the run had a group, or started apart.
    pub(super) fn gather_strays(&self, processes: &[ProcessUse], in_group: &HashSet<i64>) {
        let usage = self.usage();
        let Some(group) = &usage.group else {
            return;
        };
        for process in processes.iter().filter(|p| !in_group.contains(&p.pid)) {
            group.add(process.pid);
        }
    }

    /// The memory the run holds now: its group's figure, which leaves out
    /// cache the kernel can take back, else what its processes hold.
    pub fn held(&self) -> u64 {
        let from_group = self.usage().group.as_ref().and_then(|group| group.held());
        from_group.unwrap_or_else(|| self.rss())
    }

    /// The largest process of the last sample, by the name the kernel gives
    /// it and the memory it held. Never its command line, which can carry
    /// secrets.
    pub fn largest(&self) -> Option<(String, u64)> {
        let (pid, rss) = self.usage().largest?;
        let name = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        Some((name.trim_end().to_string(), rss))
    }
}
