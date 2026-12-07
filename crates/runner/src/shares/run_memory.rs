//! What a run's control group holds, and how a run is born in it.

use super::RunGroup;
#[cfg(target_os = "linux")]
use nix::unistd;
use std::fs;
#[cfg(target_os = "linux")]
use std::fs::OpenOptions;
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::process::Command;

/// `field` of a group's `memory.stat`, in bytes.
fn stat_field(stat: &str, field: &str) -> Option<u64> {
    stat.lines().find_map(|line| {
        let (name, value) = line.split_once(' ')?;
        (name == field).then(|| value.trim().parse().ok())?
    })
}

impl RunGroup {
    /// The memory the run holds and cannot give back: everything charged to
    /// the group less its page cache. Shared memory sits in the cache's
    /// figure and cannot be dropped, so it counts as held. None when the
    /// group's files cannot be read.
    pub fn held(&self) -> Option<u64> {
        let current: u64 = fs::read_to_string(self.dir.join("memory.current"))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        let stat = fs::read_to_string(self.dir.join("memory.stat")).ok()?;
        let cache = stat_field(&stat, "file")?.saturating_sub(stat_field(&stat, "shmem")?);
        Some(current.saturating_sub(cache))
    }

    /// Makes `command`'s process enter the group between fork and exec, so
    /// it and all it starts are the run's from their first instruction. A
    /// group that cannot be opened or written leaves the process where the
    /// runner is, as a host without groups would.
    #[cfg(target_os = "linux")]
    pub fn enter_on_spawn(&self, command: &mut Command) {
        let Ok(procs) = OpenOptions::new()
            .write(true)
            .open(self.dir.join("cgroup.procs"))
        else {
            return;
        };
        // SAFETY: write(2) on a descriptor opened before the fork is
        // async-signal-safe, which is all `pre_exec` allows: no allocation,
        // no lock. "0" names the writing process itself.
        unsafe {
            command.pre_exec(move || {
                let _ = unistd::write(&procs, b"0");
                Ok(())
            });
        }
    }

    /// Hosts without control groups have nothing to enter.
    #[cfg(not(target_os = "linux"))]
    pub fn enter_on_spawn(&self, command: &mut Command) {
        let _ = command;
    }
}
