//! A run's memory as its control group sees it: keeping every process of the
//! run in the group, what the run holds, its largest process, and the words
//! a run the memory guard stopped opens with.

use super::{Meter, ProcessUse};
use std::collections::HashSet;
use std::fs;
use std::process::Command;

/// How the error of a run stopped beside others opens: the server reads it
/// as the host's loss and queues the run again.
pub const QUEUED_STOP_OPENS: &str = "the host ran out of memory";
/// How the error of the only run stopped opens: anything else than
/// [`QUEUED_STOP_OPENS`], so the server hands the run to a person.
pub const LONE_STOP_OPENS: &str = "this run was stopped because the host ran out of memory";

/// Whether `error` is the memory guard's reason for stopping a run.
pub fn is_memory_stop(error: &str) -> bool {
    error.starts_with(QUEUED_STOP_OPENS) || error.starts_with(LONE_STOP_OPENS)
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
