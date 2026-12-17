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
mod tests {
    use super::*;
    use std::{env, fs, process};

    #[test]
    fn one_run_has_every_core_and_more_runs_split_them_evenly() {
        let cores: Vec<usize> = (0..8).collect();
        assert_eq!(core_shares(&cores, &[None]), vec![cores.clone()]);
        assert_eq!(
            core_shares(&cores, &[None; 2]),
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
        );
        assert_eq!(
            core_shares(&cores, &[None; 3]),
            vec![vec![0, 1, 2], vec![3, 4, 5], vec![6, 7]]
        );
        assert!(core_shares(&cores, &[]).is_empty());
    }

    /// A run the server limited keeps to its limit, and what it leaves goes
    /// to the runs that may still take more.
    #[test]
    fn a_limited_run_leaves_its_spare_cores_to_the_others() {
        let cores: Vec<usize> = (0..8).collect();
        // Alone and limited: the rest of the cores stay idle.
        assert_eq!(core_shares(&cores, &[Some(5)]), vec![vec![0, 1, 2, 3, 4]]);
        // A limit above the even share changes nothing.
        assert_eq!(
            core_shares(&cores, &[Some(5), None]),
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
        );
        // Under it, the other run takes what is left.
        assert_eq!(
            core_shares(&cores, &[Some(2), None]),
            vec![vec![0, 1], vec![2, 3, 4, 5, 6, 7]]
        );
        // The spare goes to the oldest run that may take it, up to its limit.
        assert_eq!(
            core_shares(&cores, &[Some(1), Some(4), Some(2)]),
            vec![vec![0], vec![1, 2, 3, 4], vec![5, 6]]
        );
        // A limit of nothing is still a core.
        assert_eq!(core_shares(&cores, &[Some(0)]), vec![vec![0]]);
    }

    /// The runner may itself be confined: its cores are what is shared.
    #[test]
    fn the_shares_come_out_of_the_cores_the_runner_has() {
        assert_eq!(
            core_shares(&[2, 3, 6, 7], &[None; 2]),
            vec![vec![2, 3], vec![6, 7]]
        );
    }

    #[test]
    fn more_runs_than_cores_still_get_a_core_each() {
        assert_eq!(
            core_shares(&[0, 1], &[None; 3]),
            vec![vec![0], vec![1], vec![0]]
        );
        assert_eq!(core_shares(&[], &[None; 2]), vec![Vec::<usize>::new(); 2]);
    }

    /// A child confined to one core sees one core, and so does what it starts.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_confined_process_and_its_children_see_only_their_share() {
        use std::process::{Command, Stdio};
        let cores = own_cores();
        let mut child = Command::new("sh")
            .args(["-c", "read go; nproc"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        confine(&[child.id() as i64], &cores[..1]);
        drop(child.stdin.take());
        let output = child.wait_with_output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1");
    }

    #[test]
    fn pressure_and_swap_are_read_from_what_the_kernel_prints() {
        let text = "some avg10=31.20 avg60=4.00 avg300=1.00 total=1\nfull avg10=22.50 avg60=3.00 avg300=0.50 total=1\n";
        assert_eq!(parse_pressure(text), Some(22.5));
        assert_eq!(parse_pressure("nothing"), None);
        assert_eq!(
            parse_swap_total("MemTotal: 10 kB\nSwapTotal:       2048 kB\n"),
            Some(2048 * 1024)
        );
        assert_eq!(parse_swap_total("SwapTotal: 0 kB"), Some(0));
    }

    const GIB: u64 = 1 << 30;
    const GOING: Guarded = Guarded {
        paused: None,
        stopping: false,
    };
    fn paused(secs: u64) -> Guarded {
        Guarded {
            paused: Some(Duration::from_secs(secs)),
            stopping: false,
        }
    }

    #[test]
    fn a_host_with_room_is_left_alone() {
        assert_eq!(
            memory_guard(8 * GIB, 2 * GIB, Some(0.0), &[GOING, GOING]),
            MemoryGuard::Fine
        );
        assert_eq!(memory_guard(0, 2 * GIB, None, &[]), MemoryGuard::Fine);
    }

    /// Short: the newest run still going is paused, then the next newest,
    /// never the last one going.
    #[test]
    fn a_short_host_pauses_the_newest_run_and_keeps_one_going() {
        let reserve = 2 * GIB;
        assert_eq!(
            memory_guard(reserve - 1, reserve, None, &[GOING, GOING, GOING]),
            MemoryGuard::Pause(2)
        );
        assert_eq!(
            memory_guard(reserve - 1, reserve, None, &[GOING, GOING, paused(5)]),
            MemoryGuard::Pause(1)
        );
        assert_eq!(
            memory_guard(reserve - 1, reserve, None, &[GOING, paused(9), paused(5)]),
            MemoryGuard::Fine
        );
        assert_eq!(
            memory_guard(reserve - 1, reserve, None, &[GOING]),
            MemoryGuard::Fine
        );
        // Stalled for memory counts as short whatever is said to be available.
        assert_eq!(
            memory_guard(8 * GIB, reserve, Some(25.0), &[GOING, GOING]),
            MemoryGuard::Pause(1)
        );
    }

    /// Nearly out (low memory and stalled): pausing has not been enough, so
    /// the newest run is stopped, a paused one before one still going.
    #[test]
    fn a_host_nearly_out_stops_the_newest_run_paused_ones_first() {
        let reserve = 2 * GIB;
        let out = reserve / 2 - 1;
        let stalled = Some(25.0);
        assert_eq!(
            memory_guard(out, reserve, stalled, &[GOING, paused(5), GOING]),
            MemoryGuard::Stop(1)
        );
        assert_eq!(
            memory_guard(out, reserve, stalled, &[GOING, GOING]),
            MemoryGuard::Stop(1)
        );
        // One already asked to stop is not asked again; the next one is.
        let stopping = Guarded {
            paused: None,
            stopping: true,
        };
        assert_eq!(
            memory_guard(out, reserve, stalled, &[GOING, GOING, stopping]),
            MemoryGuard::Stop(1)
        );
    }

    #[test]
    fn a_paused_run_goes_on_when_there_is_room_and_is_stopped_when_there_never_is() {
        let reserve = 2 * GIB;
        // Barely out of the reserve is not room yet: it would be paused again.
        assert_eq!(
            memory_guard(reserve + 1, reserve, None, &[GOING, paused(30)]),
            MemoryGuard::Fine
        );
        assert_eq!(
            memory_guard(3 * GIB, reserve, None, &[GOING, paused(30), paused(10)]),
            MemoryGuard::Resume(1)
        );
        assert_eq!(
            memory_guard(reserve + 1, reserve, None, &[GOING, paused(601)]),
            MemoryGuard::Stop(1)
        );
    }

    #[test]
    fn a_runs_limits_are_what_the_others_leave_and_an_even_share() {
        // 16 GiB, 2 kept for the host: alone a run may take the other 14.
        // With the host's memory to spare, as the old rule had it.
        assert_eq!(hard_limit(16 * GIB, 2 * GIB, 16 * GIB, GIB, 0), 14 * GIB);
        assert_eq!(
            hard_limit(16 * GIB, 2 * GIB, 16 * GIB, GIB, 5 * GIB),
            9 * GIB
        );
        // Never under what it holds already.
        assert_eq!(
            hard_limit(16 * GIB, 2 * GIB, 16 * GIB, 6 * GIB, 12 * GIB),
            6 * GIB + (256 << 20)
        );
        assert_eq!(soft_limit(16 * GIB, 2 * GIB, 1), 14 * GIB);
        assert_eq!(soft_limit(16 * GIB, 2 * GIB, 2), 7 * GIB);
        assert_eq!(soft_limit(6 * GIB, 2 * GIB, 3), 4 * GIB / 3);
    }

    /// The group files are plain files, so a directory stands in for the
    /// kernel's: what is written is what the kernel would have been told.
    #[test]
    fn a_runs_group_is_made_limited_read_and_removed() {
        let base = env::temp_dir().join(format!("hulahoop-groups-{}", process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("run-stale")).unwrap();
        fs::write(base.join("cgroup.procs"), "11\n12\n").unwrap();
        let groups = Groups::adopt(&base).unwrap();
        // The service's own processes moved to a leaf, the last one written.
        assert_eq!(
            fs::read_to_string(base.join("main/cgroup.procs")).unwrap(),
            "12"
        );
        assert_eq!(
            fs::read_to_string(base.join("cgroup.subtree_control")).unwrap(),
            "+memory +cpu"
        );
        // What a killed runner left is killed. The kernel's group would then
        // be removed; a plain directory keeps the file that was written.
        assert_eq!(
            fs::read_to_string(base.join("run-stale/cgroup.kill")).unwrap(),
            "1"
        );

        assert!(groups.for_run("../..").is_none());
        let group = groups.for_run("0193-ab/../cd").unwrap();
        assert!(base.join("run-0193-abcd").is_dir());
        group.add(77);
        assert_eq!(group.pids(), vec![77]);
        group.limit(9 * GIB, Some(4 * GIB));
        let read = |name: &str| fs::read_to_string(base.join("run-0193-abcd").join(name));
        assert_eq!(read("memory.max").unwrap(), (9 * GIB).to_string());
        assert_eq!(read("memory.high").unwrap(), (4 * GIB).to_string());
        group.limit(9 * GIB, None);
        assert_eq!(read("memory.high").unwrap(), "max");
        assert_eq!(group.oom_kills(), 0);
        fs::write(
            base.join("run-0193-abcd/memory.events"),
            "low 0\nhigh 4\nmax 9\noom 2\noom_kill 2\n",
        )
        .unwrap();
        assert_eq!(group.oom_kills(), 2);
        let _ = fs::remove_dir_all(&base);
    }

    fn rank(tier: u8, queued_ms: i64) -> Rank {
        Rank {
            due_day: u32::MAX,
            priority: 2,
            queued_ms,
            tier,
            family: 1,
        }
    }

    /// Done when 8: the order the runner puts its live runs in is best
    /// ranked first, whichever started first; ties keep the given order.
    #[test]
    fn runs_are_ordered_best_ranked_first_and_ties_keep_their_order() {
        use crate::resources::Rank;
        // The piece that entered the line first goes first, whatever the
        // tier; inside one place, the tier.
        let ranks = [rank(0, 3), rank(2, 1), rank(1, 2)];
        assert_eq!(rank_order(&ranks), vec![1, 2, 0]);
        assert_eq!(rank_order(&[rank(2, 5), rank(0, 5)]), vec![1, 0]);
        // The earlier milestone date, then priority, then the place.
        let dated = |due_day, priority, queued_ms| Rank {
            due_day,
            priority,
            queued_ms,
            tier: 1,
            family: 1,
        };
        let ranks = [
            dated(u32::MAX, 0, 1),
            dated(20_000, 3, 2),
            dated(19_000, 3, 3),
            dated(19_000, 1, 4),
        ];
        assert_eq!(rank_order(&ranks), vec![3, 2, 1, 0]);
        assert_eq!(
            rank_order(&[Rank::UNRANKED, Rank::UNRANKED, Rank::UNRANKED]),
            vec![0, 1, 2]
        );
        assert!(rank_order(&[]).is_empty());
    }

    /// Done when 8: with the host short of memory, the run last in the line
    /// is paused and then stopped even when it started first and is further
    /// along.
    #[test]
    fn the_lower_ranked_run_gives_way_whichever_started_first() {
        let reserve = 2 * GIB;
        // Live runs, oldest first: an In review run of a piece that entered
        // the line later, then a To do run of the piece that entered first.
        let ranks = [rank(0, 2), rank(2, 1)];
        let order = rank_order(&ranks);
        let guarded = vec![GOING; order.len()];
        let live = |guard: MemoryGuard| match guard {
            MemoryGuard::Pause(i) => MemoryGuard::Pause(order[i]),
            MemoryGuard::Stop(i) => MemoryGuard::Stop(order[i]),
            other => other,
        };
        assert_eq!(
            live(memory_guard(reserve - 1, reserve, None, &guarded)),
            MemoryGuard::Pause(0),
            "the later piece's run is paused, not the first piece's"
        );
        assert_eq!(
            live(memory_guard(reserve / 2 - 1, reserve, Some(25.0), &guarded)),
            MemoryGuard::Stop(0)
        );
        // Once that run is paused it is still the one stopped.
        let paused_first = [GOING, paused(5)];
        assert_eq!(
            live(memory_guard(
                reserve / 2 - 1,
                reserve,
                Some(25.0),
                &paused_first
            )),
            MemoryGuard::Stop(0)
        );
        // Places swapped: the other run gives way.
        let ranks = [rank(2, 1), rank(0, 2)];
        let order = rank_order(&ranks);
        assert_eq!(order, vec![0, 1]);
        assert_eq!(
            memory_guard(reserve - 1, reserve, None, &guarded),
            MemoryGuard::Pause(1)
        );
    }

    /// The larger share of cores goes to the better-ranked run.
    #[test]
    fn the_better_ranked_run_gets_the_larger_share_of_cores() {
        let cores = [0, 1, 2];
        let ranks = [rank(0, 2), rank(2, 1)];
        let order = rank_order(&ranks);
        let limits = vec![None; order.len()];
        let shares = core_shares(&cores, &limits);
        // Shares come out in rank order: index 0 is the best-ranked run.
        assert_eq!(order[0], 1);
        assert_eq!(shares[0].len(), 2);
        assert_eq!(shares[1].len(), 1);
    }
}
