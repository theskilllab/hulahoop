//! How live runs share the host, and what gives way when it is short.
//!
//! Cores are split evenly: one run alone may use every core, two get half
//! each, three a third, and the split is redone as runs come and go. A run is
//! confined to its share by CPU affinity, which every process it starts
//! inherits. Tools that size themselves from the cores they can see (cargo,
//! `make -j$(nproc)`, test runners) then start fewer jobs at once, and the
//! memory a build takes follows the jobs it runs, without this code knowing
//! any of those tools.
//!
//! Memory cannot be taken back from a build that holds it unless the host has
//! swap, so it is guarded instead: when the host gets short the lowest-ranked
//! run's builds are paused so the better-ranked ones can finish, and when it
//! is out the lowest-ranked run is stopped and queued again. A run alone on
//! the host is stopped only when the host is nearly out, and then it goes to
//! a person instead of being queued again. Where the service was given
//! control groups of its own, each run also gets a hard limit that only its
//! own processes pay for, and a soft one when there is swap to squeeze into.
//!
//! The deciding is in plain functions over numbers; the files and system
//! calls they drive are thin and do nothing where the host has none.

use crate::resources::Rank;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, io, thread};

mod room;
mod run_memory;

#[cfg(test)]
pub use room::LIGHT_HEADROOM;
pub use room::{light_limits, room_shares};

/// The indices of `ranks`, best ranked first. Runs of equal rank keep the
/// order they were given in, which is oldest first. Every ordering of live
/// runs below is by this, so the lowest-ranked run is the one that gives way.
pub fn rank_order(ranks: &[Rank]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..ranks.len()).collect();
    order.sort_by_key(|&run| ranks[run]);
    order
}

/// The cores each live run may use, best-ranked run first, out of the cores the
/// runner itself may use. `limits` has one entry per run: the most cores it
/// may have, or none.
///
/// Shares are even and differ by one core at most, the best-ranked runs getting the
/// larger ones. A run limited to fewer than its even share leaves the rest to
/// the runs that may still take more, best-ranked first; cores nobody may take
/// stay idle. With more runs than cores every run still gets one, shared with
/// others.
pub fn core_shares(cores: &[usize], limits: &[Option<usize>]) -> Vec<Vec<usize>> {
    let runs = limits.len();
    if runs == 0 || cores.is_empty() {
        return vec![Vec::new(); runs];
    }
    if runs >= cores.len() {
        return (0..runs)
            .map(|run| vec![cores[run % cores.len()]])
            .collect();
    }
    let limit = |run: usize| limits[run].map_or(usize::MAX, |most| most.max(1));
    let (each, extra) = (cores.len() / runs, cores.len() % runs);
    let mut take: Vec<usize> = (0..runs)
        .map(|run| (each + usize::from(run < extra)).min(limit(run)))
        .collect();
    let mut spare = cores.len() - take.iter().sum::<usize>();
    while spare > 0 {
        let Some(run) = (0..runs).find(|&run| take[run] < limit(run)) else {
            break;
        };
        let more = spare.min(limit(run) - take[run]);
        take[run] += more;
        spare -= more;
    }
    let mut next = 0;
    take.into_iter()
        .map(|take| {
            let share = cores[next..next + take].to_vec();
            next += take;
            share
        })
        .collect()
}

/// The cores this process may run on, which is what there is to share.
pub fn own_cores() -> Vec<usize> {
    #[cfg(target_os = "linux")]
    {
        use nix::sched::{sched_getaffinity, CpuSet};
        use nix::unistd::Pid;
        if let Ok(set) = sched_getaffinity(Pid::from_raw(0)) {
            let cores: Vec<usize> = (0..CpuSet::count())
                .filter(|&core| set.is_set(core).unwrap_or(false))
                .collect();
            if !cores.is_empty() {
                return cores;
            }
        }
    }
    let count = thread::available_parallelism()
        .map(|cores| cores.get())
        .unwrap_or(1);
    (0..count).collect()
}

/// Confines every thread of `pids` to `cores`. What those processes start
/// afterwards inherits it. A process that is gone, or a host that has no
/// affinity, is passed over.
pub fn confine(pids: &[i64], cores: &[usize]) {
    #[cfg(target_os = "linux")]
    {
        use nix::sched::{sched_setaffinity, CpuSet};
        use nix::unistd::Pid;
        if cores.is_empty() {
            return;
        }
        let mut set = CpuSet::new();
        for &core in cores {
            let _ = set.set(core);
        }
        for &pid in pids {
            // Affinity is a thread's: every task of the process is set.
            let tasks: Vec<i32> = fs::read_dir(format!("/proc/{pid}/task"))
                .map(|entries| {
                    entries
                        .flatten()
                        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
                        .collect()
                })
                .unwrap_or_default();
            for task in tasks {
                let _ = sched_setaffinity(Pid::from_raw(task), &set);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (pids, cores);
    }
}

/// The share of the last ten seconds in which every task on the host was
/// stalled waiting for memory, from `/proc/pressure/memory`.
pub fn parse_pressure(text: &str) -> Option<f64> {
    text.lines()
        .find(|line| line.starts_with("full "))?
        .split_whitespace()
        .find_map(|field| field.strip_prefix("avg10="))?
        .parse()
        .ok()
}

/// `SwapTotal` from `/proc/meminfo`, in bytes.
pub fn parse_swap_total(text: &str) -> Option<u64> {
    text.lines()
        .find(|line| line.starts_with("SwapTotal:"))?
        .split_whitespace()
        .nth(1)?
        .parse::<u64>()
        .ok()
        .map(|kib| kib * 1024)
}

/// How stalled the host is for memory, when it can say.
pub fn memory_pressure() -> Option<f64> {
    parse_pressure(&fs::read_to_string("/proc/pressure/memory").ok()?)
}

/// Whether the host has swap to push a squeezed run's memory into.
pub fn has_swap() -> bool {
    fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| parse_swap_total(&text))
        .is_some_and(|bytes| bytes > 0)
}

/// Stalled this much of the time, the host is short of memory whatever it
/// says is available; stalled this much with little available, it is out.
const STALLED_SHORT: f64 = 20.0;
/// Under this much available memory a run is stopped whatever the stall
/// figure says: the kernel's own killer is close, and it does not rank.
pub const VERY_LOW: u64 = 512 << 20;
/// What a run's ceiling leaves the host of what it has available now.
pub const CEILING_KEEPS: u64 = 1 << 30;
/// A paused run that the host still has no room for after this long is
/// stopped and queued again: its agent cannot wait on a build for ever.
pub const PAUSED_AT_MOST: Duration = Duration::from_secs(10 * 60);

/// One live run as the memory guard sees it, best-ranked first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guarded {
    /// Its builds are paused, and for how long they have been.
    pub paused: Option<Duration>,
    /// It was already asked to stop.
    pub stopping: bool,
}

/// What the memory guard does about the host now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryGuard {
    Fine,
    /// Pause the builds of the run at this index.
    Pause(usize),
    /// Let the run at this index go on.
    Resume(usize),
    /// Stop the run at this index; it is queued again.
    Stop(usize),
    /// Stop the run at this index, the only one: restarting it would meet
    /// the same wall, so it goes to a person.
    StopLone(usize),
}

/// Decides what gives way. `available` and `reserve` are bytes of memory;
/// `stalled` is [`memory_pressure`], and counts as nothing when unknown.
///
/// Under [`VERY_LOW`] the last run (the lowest-ranked) is stopped, a paused
/// one first, since a paused build still holds what it took; so it is when
/// under half the reserve and stalled a fifth of the time. Low memory with
/// nothing stalled is not trouble yet. A lone run is stopped only under the
/// floor: above it, its own ceiling ends a process inside it, which costs
/// less than its turn, and a paused one goes on, nobody being left to wait
/// for. With company, short (inside the reserve, or stalled a fifth of the
/// time) pauses the last run still going while another is left to finish;
/// room again (half as much again as the reserve) lets the first paused run
/// go on, and a run paused longer than [`PAUSED_AT_MOST`] is stopped. One
/// step at a time; the caller waits between steps for the host to show what
/// the last one did.
pub fn memory_guard(
    available: u64,
    reserve: u64,
    stalled: Option<f64>,
    runs: &[Guarded],
) -> MemoryGuard {
    let stalled = stalled.unwrap_or(0.0);
    let very_low = available < VERY_LOW;
    let live: Vec<usize> = (0..runs.len()).filter(|&i| !runs[i].stopping).collect();
    match live.as_slice() {
        [] => MemoryGuard::Fine,
        [only] => lone_guard(very_low, *only, &runs[*only]),
        _ if very_low || (available < reserve / 2 && stalled >= STALLED_SHORT) => {
            stop_newest(runs, &live)
        }
        _ => share_guard(available, reserve, stalled, runs, &live),
    }
}

/// The only live run: stopped under the floor, else left going.
fn lone_guard(very_low: bool, index: usize, run: &Guarded) -> MemoryGuard {
    if very_low {
        MemoryGuard::StopLone(index)
    } else if run.paused.is_some() {
        MemoryGuard::Resume(index)
    } else {
        MemoryGuard::Fine
    }
}

/// The last of the `live` runs is stopped, a paused one before one going.
fn stop_newest(runs: &[Guarded], live: &[usize]) -> MemoryGuard {
    let newest = |paused: bool| {
        live.iter()
            .rev()
            .find(|&&i| runs[i].paused.is_some() == paused)
    };
    match newest(true).or_else(|| newest(false)) {
        Some(&index) => MemoryGuard::Stop(index),
        None => MemoryGuard::Fine,
    }
}

/// Two or more live runs and the host not out: pause, resume, or stop one
/// that has waited too long.
fn share_guard(
    available: u64,
    reserve: u64,
    stalled: f64,
    runs: &[Guarded],
    live: &[usize],
) -> MemoryGuard {
    if let Some(&index) = live
        .iter()
        .find(|&&i| runs[i].paused.is_some_and(|for_| for_ >= PAUSED_AT_MOST))
    {
        return MemoryGuard::Stop(index);
    }
    if available < reserve || stalled >= STALLED_SHORT {
        let going: Vec<usize> = live
            .iter()
            .copied()
            .filter(|&i| runs[i].paused.is_none())
            .collect();
        return match going.as_slice() {
            [_, .., newest] => MemoryGuard::Pause(*newest),
            _ => MemoryGuard::Fine,
        };
    }
    if available >= reserve + reserve / 2 {
        if let Some(&index) = live.iter().find(|&&i| runs[i].paused.is_some()) {
            return MemoryGuard::Resume(index);
        }
    }
    MemoryGuard::Fine
}

/// The most memory a run may hold before the kernel takes one of its own
/// processes: what the host has for runs less what the other runs hold, and
/// never more than it holds plus what the host has available, less
/// [`CEILING_KEEPS`]. Other services count through `available`, which a
/// figure from the total alone would miss. The first part is never less than
/// what the run holds plus a little; when the host has nothing to spare the
/// ceiling is what it holds, so its next allocation ends one of its own
/// processes rather than the host's.
pub fn hard_limit(memory_total: u64, reserve: u64, available: u64, own: u64, others: u64) -> u64 {
    let budget = memory_total
        .saturating_sub(reserve)
        .saturating_sub(others)
        .max(own.saturating_add(256 << 20));
    budget.min(own.saturating_add(available.saturating_sub(CEILING_KEEPS)))
}

/// The level above which a run is squeezed into swap: an even share of what
/// the host has for runs.
pub fn soft_limit(memory_total: u64, reserve: u64, runs: usize) -> u64 {
    memory_total.saturating_sub(reserve) / runs.max(1) as u64
}

/// Control groups the service was given to manage: one per run under the
/// runner's own, so a limit and its kills are one run's alone.
///
/// Only used when `HULAHOOP_CGROUPS=1` says the service's group was delegated
/// to it (`Delegate=yes` in its unit). Without that word systemd owns the
/// tree and may undo whatever is made here, so nothing is.
#[derive(Debug, Clone)]
pub struct Groups {
    base: PathBuf,
}

impl Groups {
    /// The runner's own group on a cgroup v2 host that delegated it.
    pub fn detect() -> Option<Groups> {
        if env::var("HULAHOOP_CGROUPS").ok().as_deref() != Some("1") {
            return None;
        }
        let own = fs::read_to_string("/proc/self/cgroup").ok()?;
        let path = own.lines().find_map(|line| line.strip_prefix("0::"))?;
        let base = Path::new("/sys/fs/cgroup").join(path.trim_start_matches('/'));
        match Groups::adopt(&base) {
            Ok(groups) => {
                tracing::info!(group = %base.display(), "each run gets a control group of its own");
                Some(groups)
            }
            Err(error) => {
                tracing::warn!(%error, group = %base.display(), "control groups were asked for but cannot be used; runs share the service's");
                None
            }
        }
    }

    /// Makes `base` fit to hold a group per run: a group with processes of
    /// its own cannot hand controllers to children, so everything in it
    /// moves to a leaf first. Groups a killed runner left are removed.
    pub fn adopt(base: &Path) -> io::Result<Groups> {
        let leaf = base.join("main");
        fs::create_dir_all(&leaf)?;
        let procs = fs::read_to_string(base.join("cgroup.procs"))?;
        for pid in procs.lines().filter(|pid| !pid.trim().is_empty()) {
            // One that exited between the read and the write is no loss.
            let _ = fs::write(leaf.join("cgroup.procs"), pid.trim());
        }
        fs::write(base.join("cgroup.subtree_control"), "+memory +cpu")?;
        let groups = Groups {
            base: base.to_path_buf(),
        };
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with("run-") {
                    let _ = fs::write(entry.path().join("cgroup.kill"), "1");
                    let _ = fs::remove_dir(entry.path());
                }
            }
        }
        Ok(groups)
    }

    /// A group for the run `id`; none when it cannot be made.
    pub fn for_run(&self, id: &str) -> Option<RunGroup> {
        let name: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        if name.is_empty() {
            return None;
        }
        let dir = self.base.join(format!("run-{name}"));
        fs::create_dir_all(&dir).ok()?;
        Some(RunGroup { dir })
    }
}

/// One run's control group.
#[derive(Debug)]
pub struct RunGroup {
    dir: PathBuf,
}

impl RunGroup {
    /// Puts `pid` in the group; what it starts afterwards is born there.
    pub fn add(&self, pid: i64) {
        let _ = fs::write(self.dir.join("cgroup.procs"), pid.to_string());
    }

    /// Every process in the group now.
    pub fn pids(&self) -> Vec<i64> {
        fs::read_to_string(self.dir.join("cgroup.procs"))
            .map(|text| {
                text.lines()
                    .filter_map(|pid| pid.trim().parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Sets the hard limit, and the soft one when there is one to set.
    pub fn limit(&self, hard: u64, soft: Option<u64>) {
        let _ = fs::write(self.dir.join("memory.max"), hard.to_string());
        let soft = soft.map_or("max".to_string(), |bytes| bytes.to_string());
        let _ = fs::write(self.dir.join("memory.high"), soft);
    }

    /// How many of the run's processes the kernel killed at its limit.
    pub fn oom_kills(&self) -> u64 {
        fs::read_to_string(self.dir.join("memory.events"))
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("oom_kill "))?
                    .trim()
                    .parse()
                    .ok()
            })
            .unwrap_or(0)
    }

    /// Kills whatever is left in the group and removes it.
    pub fn close(&self) {
        if !self.pids().is_empty() {
            let _ = fs::write(self.dir.join("cgroup.kill"), "1");
            thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
#[path = "shares/tests/memory.rs"]
mod memory_tests;

#[cfg(test)]
#[path = "shares/tests/room.rs"]
mod room_tests;

#[cfg(test)]
mod tests;
