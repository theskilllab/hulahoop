//! What a run takes from the host, and how much room the host has left.
//!
//! The runner samples each run on every heartbeat: the memory all of its
//! processes hold together, and the CPU time they spent. A run is everything
//! its agent started, not the agent's process group alone: both harnesses put
//! the commands they run in groups of their own, and a build's compilers are
//! where the memory goes. When the
//! run is over it reports the peak memory, the average cores it kept busy and
//! how much its checkout grew, and the server predicts the next run's need
//! from those. Before each claim the runner works out the room it has for one
//! more run, keeping a reserve for the host and what its live runs are still
//! expected to take.
//!
//! Linux reads `/proc`; macOS asks `ps`, `vm_stat`, `sysctl` and `df`. The
//! parsers are plain functions over text, so they are tested on fixtures.

use crate::shares;
use crate::shares::RunGroup;
use nix::sys::signal;
use nix::sys::signal::Signal;
use nix::unistd::Pid;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::MutexGuard;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use std::{thread, time};

mod room;
mod run_memory;

use run_memory::is_memory_stop;

const GIB: u64 = 1 << 30;

/// Where a run ranked when the server claimed it for this runner; lower is
/// better. Fields compare in order, so the derived order is the ranking: the
/// earliest milestone date, the priority, the piece of work's place in the
/// line, then the task closest to done. When the host is short, the run last
/// in the line gives way first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    /// Days since 1970-01-01 of the milestone's date; `u32::MAX` for none.
    pub due_day: u32,
    pub priority: u8,
    /// When the run's piece of work entered the line.
    pub queued_ms: i64,
    pub tier: u8,
    /// 0 when the task's family is underway, 1 when not.
    pub family: u8,
}

impl Rank {
    /// What a claim from an older server says: all runs rank alike, so they
    /// keep the oldest-first order they were given in.
    pub const UNRANKED: Rank = Rank {
        due_day: u32::MAX,
        priority: 0,
        queued_ms: 0,
        tier: 0,
        family: 0,
    };

    fn from_envelope(rank: &Value) -> Rank {
        let (Some(tier), Some(priority), Some(queued_ms)) = (
            rank["tier"].as_u64(),
            rank["priority"].as_u64(),
            rank["queuedAtMs"].as_i64(),
        ) else {
            return Rank::UNRANKED;
        };
        Rank {
            due_day: rank["dueDay"]
                .as_u64()
                .map_or(u32::MAX, |day| day.min(u64::from(u32::MAX)) as u32),
            priority: priority.min(u64::from(u8::MAX)) as u8,
            queued_ms,
            tier: tier.min(u64::from(u8::MAX)) as u8,
            // An older server does not send it: no family counts as underway.
            family: rank["family"]
                .as_u64()
                .map_or(1, |family| family.min(1) as u8),
        }
    }
}

/// What the server expects a run to take while it runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Need {
    pub memory_bytes: u64,
    pub disk_bytes: u64,
    pub cpu_cores: f64,
    /// The most cores the run may have: more and its memory would not fit
    /// the host. None when the server set no limit.
    pub max_cores: Option<usize>,
    pub rank: Rank,
    /// The run starts light: `memory_bytes` is its allowance until it is
    /// granted build room.
    pub light: bool,
}

impl Need {
    /// What an older server that predicts nothing is assumed to mean: the
    /// same defaults the server uses for a run with no history.
    pub const DEFAULT: Need = Need {
        memory_bytes: 3 * GIB,
        disk_bytes: 4 * GIB,
        cpu_cores: 1.0,
        max_cores: None,
        rank: Rank::UNRANKED,
        light: false,
    };

    /// The `need` of a claim envelope; the defaults when the server sent none.
    pub fn from_envelope(need: &Value) -> Need {
        if !need.is_object() {
            return Need::DEFAULT;
        }
        Need {
            memory_bytes: need["memoryBytes"]
                .as_u64()
                .unwrap_or(Need::DEFAULT.memory_bytes),
            disk_bytes: need["diskBytes"]
                .as_u64()
                .unwrap_or(Need::DEFAULT.disk_bytes),
            cpu_cores: need["cpuCores"].as_f64().unwrap_or(Need::DEFAULT.cpu_cores),
            max_cores: need["maxCores"]
                .as_u64()
                .filter(|cores| *cores > 0)
                .map(|cores| cores as usize),
            rank: Rank::from_envelope(&need["rank"]),
            light: need["light"].as_bool().unwrap_or(false),
        }
    }
}

/// One process of a run's group, as one sample saw it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessUse {
    pub pid: i64,
    /// When the process started, in clock ticks since boot; zero when `ps`
    /// cannot say. A pid the system reused names another process.
    pub start: u64,
    pub ppid: i64,
    pub pgrp: i64,
    pub rss_bytes: u64,
    /// CPU seconds the process spent itself.
    pub own_cpu_secs: f64,
    /// CPU seconds of the children it has reaped; `ps` cannot tell, so zero there.
    pub children_cpu_secs: f64,
}

/// One line of `/proc/<pid>/stat`. The command name sits in parentheses and
/// may itself hold spaces and parentheses, so the fields are counted from the
/// last `)`.
pub fn parse_proc_stat(line: &str, page_size: u64, ticks_per_sec: f64) -> Option<ProcessUse> {
    let pid: i64 = line.split_whitespace().next()?.parse().ok()?;
    let rest = &line[line.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the name: state(3) ppid(4) pgrp(5) ... utime(14) stime(15)
    // cutime(16) cstime(17) ... starttime(22) ... rss(24), counted from 1 for
    // the pid.
    let field = |n: usize| -> Option<i64> { fields.get(n - 3)?.parse().ok() };
    let ticks = |a: usize, b: usize| -> Option<f64> {
        Some((field(a)?.max(0) + field(b)?.max(0)) as f64 / ticks_per_sec)
    };
    Some(ProcessUse {
        pid,
        start: field(22)?.max(0) as u64,
        ppid: field(4)?,
        pgrp: field(5)?,
        rss_bytes: (field(24)?.max(0) as u64).saturating_mul(page_size),
        own_cpu_secs: ticks(14, 15)?,
        children_cpu_secs: ticks(16, 17)?,
    })
}

/// `MemTotal` and `MemAvailable` from `/proc/meminfo`, in bytes.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let mut total = None;
    let mut available = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let key = parts.next();
        let kib = parts.next().and_then(|value| value.parse::<u64>().ok());
        match key {
            Some("MemTotal:") => total = kib.map(|k| k * 1024),
            Some("MemAvailable:") => available = kib.map(|k| k * 1024),
            _ => {}
        }
    }
    Some((total?, available?))
}

/// Free plus inactive pages from macOS `vm_stat`, in bytes: what the kernel
/// can hand out without swapping much.
pub fn parse_vm_stat(text: &str) -> Option<u64> {
    let page_size: u64 = text
        .lines()
        .next()?
        .split("page size of")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |name: &str| -> Option<u64> {
        text.lines()
            .find(|line| line.trim_start().starts_with(name))?
            .split(':')
            .nth(1)?
            .trim()
            .trim_end_matches('.')
            .parse()
            .ok()
    };
    Some((pages("Pages free")? + pages("Pages inactive")?) * page_size)
}

/// `ps`'s cumulative CPU time: `[[dd-]hh:]mm:ss[.ss]`, in seconds.
pub fn parse_ps_time(text: &str) -> Option<f64> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<f64>().ok()?, clock),
        None => (0.0, text),
    };
    let mut seconds = 0.0;
    for part in clock.split(':') {
        seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(days * 86_400.0 + seconds)
}

/// The output of `ps -A -o pid=,ppid=,pgid=,rss=,time=`; `rss` is in KiB.
pub fn parse_ps(text: &str) -> Vec<ProcessUse> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 5 {
                return None;
            }
            Some(ProcessUse {
                pid: fields[0].parse().ok()?,
                start: 0,
                ppid: fields[1].parse().ok()?,
                pgrp: fields[2].parse().ok()?,
                rss_bytes: fields[3].parse::<u64>().ok()?.saturating_mul(1024),
                own_cpu_secs: parse_ps_time(fields[4])?,
                children_cpu_secs: 0.0,
            })
        })
        .collect()
}

/// Total and available bytes of the filesystem `df -Pk` describes. The
/// device and the mount point may hold spaces, so the numbers are found as
/// the three in a row before the capacity percentage.
pub fn parse_df(text: &str) -> Option<(u64, u64)> {
    let line = text.lines().nth(1)?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    let at = fields.iter().position(|field| {
        field.ends_with('%') && field[..field.len() - 1].parse::<u64>().is_ok()
    })?;
    if at < 3 {
        return None;
    }
    let number = |index: usize| fields[index].parse::<u64>().ok();
    let total = number(at - 3)?;
    let available = number(at - 1)?;
    Some((total * 1024, available * 1024))
}

fn getconf(name: &str) -> Option<u64> {
    let output = Command::new("getconf").arg(name).output().ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

fn page_size() -> u64 {
    static PAGE: OnceLock<u64> = OnceLock::new();
    *PAGE.get_or_init(|| getconf("PAGESIZE").filter(|&size| size > 0).unwrap_or(4096))
}

fn ticks_per_sec() -> f64 {
    static TICKS: OnceLock<f64> = OnceLock::new();
    *TICKS.get_or_init(|| {
        getconf("CLK_TCK")
            .filter(|&ticks| ticks > 0)
            .map(|ticks| ticks as f64)
            .unwrap_or(100.0)
    })
}

/// The marker a completion carries for measures taken over the whole tree.
pub const SCOPE_TREE: &str = "tree";

/// How much likelier the kernel is to take one of a run's processes than the
/// runner or the server when the host runs out of memory. Children inherit it.
const RUN_OOM_SCORE: &str = "500";

/// Marks `pid`, and everything it starts from now on, as what the kernel should
/// kill first when memory runs out. A process may always raise its own score,
/// and a parent its child's; nothing here needs a privilege. Linux only: where
/// there is no such file this does nothing.
pub fn prefer_as_oom_victim(pid: u32) {
    let _ = fs::write(format!("/proc/{pid}/oom_score_adj"), RUN_OOM_SCORE);
}

/// Every process of the run whose agent leads the group `pgid`: the group
/// itself, every process in `known` that is still alive, and everything
/// descended from any of those. `known` is what earlier samples saw of the
/// run, as (pid, start time), so a process whose parent has since exited is
/// still counted although nothing above it links it to the agent any more.
pub fn tree_of(all: &[ProcessUse], pgid: i64, known: &HashSet<(i64, u64)>) -> Vec<ProcessUse> {
    if pgid <= 0 {
        return Vec::new();
    }
    let mut inside: HashSet<i64> = all
        .iter()
        .filter(|process| process.pgrp == pgid || known.contains(&(process.pid, process.start)))
        .map(|process| process.pid)
        .collect();
    // A child is listed after its parent only by chance, so pass over the
    // table until a pass adds nothing.
    loop {
        let before = inside.len();
        for process in all {
            if process.ppid > 1 && inside.contains(&process.ppid) {
                inside.insert(process.pid);
            }
        }
        if inside.len() == before {
            break;
        }
    }
    all.iter()
        .filter(|process| inside.contains(&process.pid))
        .copied()
        .collect()
}

/// Every process on the host, now.
pub fn all_processes() -> Vec<ProcessUse> {
    if let Ok(entries) = fs::read_dir("/proc") {
        let (page, ticks) = (page_size(), ticks_per_sec());
        let found: Vec<ProcessUse> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.bytes().all(|b| b.is_ascii_digit()))
            })
            .filter_map(|entry| fs::read_to_string(entry.path().join("stat")).ok())
            .filter_map(|line| parse_proc_stat(&line, page, ticks))
            .collect();
        if !found.is_empty() || Path::new("/proc/self/stat").exists() {
            return found;
        }
    }
    let Ok(output) = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,pgid=,rss=,time="])
        .output()
    else {
        return Vec::new();
    };
    parse_ps(&String::from_utf8_lossy(&output.stdout))
}

/// CPU seconds a process group spent, as far as samples can tell.
///
/// A process that exits between samples is gone from the next one. If an
/// ancestor of it is still in the group, that ancestor (or a parent it
/// reaped in turn) reaped it, and its time now shows in the ancestor's
/// children time, so it is dropped to avoid counting it twice; otherwise the
/// last time it was seen with is kept. A process is its pid and its start
/// time, so a pid the system handed out again starts from nothing.
#[derive(Debug, Default)]
pub struct CpuTracker {
    /// pid → what the last sample saw of it.
    live: HashMap<i64, Seen>,
    gone: f64,
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    start: u64,
    ppid: i64,
    /// The most CPU seconds it was seen with.
    seconds: f64,
}

impl CpuTracker {
    pub fn observe(&mut self, processes: &[ProcessUse]) {
        let now: HashMap<i64, &ProcessUse> = processes.iter().map(|p| (p.pid, p)).collect();
        let still = |pid: i64, start: u64| now.get(&pid).is_some_and(|p| p.start == start);
        for (pid, seen) in &self.live {
            if still(*pid, seen.start) {
                continue;
            }
            // Up the tree as the last sample knew it, through ancestors that
            // are gone too, to one still here: that one has the time.
            let mut ancestor = seen.ppid;
            let mut reaped = false;
            for _ in 0..self.live.len() {
                if let Some(parent) = self.live.get(&ancestor) {
                    if still(ancestor, parent.start) {
                        reaped = true;
                        break;
                    }
                    ancestor = parent.ppid;
                } else {
                    break;
                }
            }
            if !reaped {
                self.gone += seen.seconds;
            }
        }
        let mut live = HashMap::with_capacity(processes.len());
        for process in processes {
            let now = process.own_cpu_secs + process.children_cpu_secs;
            let before = self
                .live
                .get(&process.pid)
                .filter(|seen| seen.start == process.start)
                .map(|seen| seen.seconds)
                .unwrap_or(0.0);
            live.insert(
                process.pid,
                Seen {
                    start: process.start,
                    ppid: process.ppid,
                    seconds: now.max(before),
                },
            );
        }
        self.live = live;
    }

    pub fn seconds(&self) -> f64 {
        self.gone + self.live.values().map(|seen| seen.seconds).sum::<f64>()
    }
}

#[derive(Debug, Default)]
struct Usage {
    peak_rss: u64,
    cpu: CpuTracker,
    first: Option<Instant>,
    last: Option<Instant>,
    disk_before: Option<u64>,
    disk_after: Option<u64>,
    /// The checkout the run grows, while it runs.
    disk_path: Option<PathBuf>,
    /// The run's processes as the last sample saw them, as (pid, start time).
    known: HashSet<(i64, u64)>,
    /// The process groups those processes are in.
    groups: Vec<i64>,
    /// The most memory one process of the run held: the least the run can
    /// work with however few jobs it runs at once.
    peak_process: u64,
    /// How many cores the run was allowed when its memory peaked.
    cores_at_peak: usize,
    /// The cores the run is confined to; empty before it was given a share.
    cores: Vec<usize>,
    /// The run's control group, on a host that gave the service its own.
    group: Option<RunGroup>,
    /// Since when the run's builds are paused for memory.
    paused: Option<Instant>,
    /// The largest process of the last sample, as (pid, memory held).
    largest: Option<(i64, u64)>,
}

/// One live run's need and what it has used so far, shared between the run
/// and the loop that decides whether another run fits beside it.
#[derive(Debug)]
pub struct Meter {
    /// The need the run was claimed with; read through `need()`.
    first: Need,
    /// The build room the server granted a light run, once.
    granted: OnceLock<Need>,
    /// Whether the agent's process lives: a light run's ceiling holds only then.
    agent_live: AtomicBool,
    rss: AtomicU64,
    /// How much the run's checkout has grown so far, as last walked.
    grown: AtomicU64,
    usage: Mutex<Usage>,
    /// The group last sampled for the run: its agent, or the command that
    /// works for it now.
    lead: AtomicI64,
    /// The agent's own group, which is never paused: an agent that stops
    /// answering its model loses the turn.
    agent: AtomicI64,
    paused: AtomicBool,
}

/// Sends `signal` to each process group; one that is gone is passed over.
fn signal_groups(groups: &[i64], signal: Signal) {
    for group in groups {
        if *group > 1 {
            let _ = signal::killpg(Pid::from_raw(*group as i32), signal);
        }
    }
}

/// What one live run holds of the host now, and what it is expected to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveUse {
    pub need: Need,
    pub rss: u64,
    pub grown: u64,
}

impl Meter {
    pub fn new(need: Need) -> Arc<Meter> {
        Arc::new(Meter {
            first: need,
            granted: OnceLock::new(),
            agent_live: AtomicBool::new(false),
            rss: AtomicU64::new(0),
            grown: AtomicU64::new(0),
            usage: Mutex::new(Usage::default()),
            lead: AtomicI64::new(0),
            agent: AtomicI64::new(0),
            paused: AtomicBool::new(false),
        })
    }

    fn usage(&self) -> MutexGuard<'_, Usage> {
        self.usage
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Samples everything the run started and folds it into the totals.
    ///
    /// The same pass keeps the run where it was put: any of its processes
    /// outside the run's control group joins it, every process is confined
    /// to the run's share of cores, and while the run is paused whatever it
    /// started since is paused too.
    pub fn sample(&self, pgid: i64) {
        self.lead.store(pgid, Ordering::Relaxed);
        let all = all_processes();
        let (mut known, in_group) = {
            let usage = self.usage();
            let in_group: HashSet<i64> = usage
                .group
                .as_ref()
                .map(|group| group.pids().into_iter().collect())
                .unwrap_or_default();
            (usage.known.clone(), in_group)
        };
        // What the kernel lists in the run's group is the run's, whoever its
        // parent is now.
        known.extend(
            all.iter()
                .filter(|process| in_group.contains(&process.pid))
                .map(|process| (process.pid, process.start)),
        );
        let processes = tree_of(&all, pgid, &known);
        self.gather_strays(&processes, &in_group);
        self.observe(&processes, Instant::now());
        self.hold(&processes);
    }

    /// Samples again with the group last sampled, so a change of share or a
    /// pause reaches the run's processes now and not on its next heartbeat.
    pub fn refresh(&self) {
        let lead = self.lead.load(Ordering::Relaxed);
        if lead > 0 {
            self.sample(lead);
        }
    }

    /// Applies the run's share of cores and its pause to `processes`.
    fn hold(&self, processes: &[ProcessUse]) {
        let cores = self.usage().cores.clone();
        if !cores.is_empty() {
            let pids: Vec<i64> = processes.iter().map(|process| process.pid).collect();
            shares::confine(&pids, &cores);
        }
        if self.paused.load(Ordering::Relaxed) {
            signal_groups(&self.builds(), Signal::SIGSTOP);
        }
    }

    /// The groups of what the run started, without the agent's own.
    fn builds(&self) -> Vec<i64> {
        let agent = self.agent.load(Ordering::Relaxed);
        let mut groups = self.groups();
        groups.retain(|group| *group != agent);
        groups
    }

    /// `pgid` is the agent itself, which a pause leaves running.
    pub fn agent_is(&self, pgid: i64) {
        self.agent.store(pgid, Ordering::Relaxed);
    }

    /// The most cores the server allows the run, when it set a limit.
    pub fn max_cores(&self) -> Option<usize> {
        self.need().max_cores
    }

    /// Confines the run to `cores` from now on. Returns whether that changed.
    pub fn set_cores(&self, cores: &[usize]) -> bool {
        let mut usage = self.usage();
        if usage.cores == cores {
            return false;
        }
        usage.cores = cores.to_vec();
        true
    }

    /// Puts the run in a control group of its own.
    pub fn join(&self, group: RunGroup) {
        self.usage().group = Some(group);
    }

    /// Sets the run's memory limits, where it has a group to set them on.
    pub fn limit(&self, hard: u64, soft: Option<u64>) {
        if let Some(group) = &self.usage().group {
            group.limit(hard, soft);
        }
    }

    /// How many of the run's processes the kernel killed at its limit.
    pub fn oom_kills(&self) -> u64 {
        self.usage()
            .group
            .as_ref()
            .map_or(0, |group| group.oom_kills())
    }

    /// The run is over: whatever is left in its group is killed with it.
    pub fn close_group(&self) {
        let group = self.usage().group.take();
        if let Some(group) = group {
            group.close();
        }
    }

    /// Pauses what the run started so that older runs can finish. The agent
    /// itself goes on waiting for it.
    pub fn pause(&self) {
        if !self.paused.swap(true, Ordering::Relaxed) {
            self.usage().paused = Some(Instant::now());
            self.refresh();
            signal_groups(&self.builds(), Signal::SIGSTOP);
        }
    }

    /// Lets a paused run go on. Also called before it is stopped: a process
    /// that is paused does not hear the request to end.
    pub fn resume(&self) {
        if self.paused.swap(false, Ordering::Relaxed) {
            self.usage().paused = None;
            signal_groups(&self.groups(), Signal::SIGCONT);
        }
    }

    /// How long the run has been paused, when it is.
    pub fn paused_for(&self) -> Option<time::Duration> {
        self.usage().paused.map(|since| since.elapsed())
    }

    /// The process groups the run's processes were in when last sampled. The
    /// agent's own group is one of them; the commands it started are the rest.
    pub fn groups(&self) -> Vec<i64> {
        self.usage().groups.clone()
    }

    pub fn observe(&self, processes: &[ProcessUse], at: Instant) {
        let rss: u64 = processes.iter().map(|p| p.rss_bytes).sum();
        self.rss.store(rss, Ordering::Relaxed);
        let mut usage = self.usage();
        if rss > usage.peak_rss {
            usage.cores_at_peak = usage.cores.len();
        }
        usage.largest = processes
            .iter()
            .max_by_key(|p| p.rss_bytes)
            .map(|p| (p.pid, p.rss_bytes));
        let largest = usage.largest.map_or(0, |(_, rss)| rss);
        usage.peak_process = usage.peak_process.max(largest);
        usage.known = processes.iter().map(|p| (p.pid, p.start)).collect();
        let mut groups: Vec<i64> = processes.iter().map(|p| p.pgrp).collect();
        groups.sort_unstable();
        groups.dedup();
        usage.groups = groups;
        usage.peak_rss = usage.peak_rss.max(rss);
        usage.cpu.observe(processes);
        usage.first.get_or_insert(at);
        usage.last = Some(at);
    }

    /// The memory the run's processes hold now.
    pub fn rss(&self) -> u64 {
        self.rss.load(Ordering::Relaxed)
    }

    /// What the run holds now beside what it is expected to.
    pub fn live_use(&self) -> LiveUse {
        LiveUse {
            need: self.need(),
            rss: self.rss(),
            grown: self.grown.load(Ordering::Relaxed),
        }
    }

    /// The agent is gone; what it holds is nothing.
    pub fn stopped(&self) {
        self.rss.store(0, Ordering::Relaxed);
    }

    /// The run grows `path`, which held `before` bytes when it started; the
    /// growth is walked now and then while the run goes (`sample_disk`).
    pub fn watch_disk(&self, path: &Path, before: u64) {
        let mut usage = self.usage();
        usage.disk_before = Some(before);
        usage.disk_path = Some(path.to_path_buf());
    }

    /// Walks the watched checkout. Slow on a big one, so it runs on a thread
    /// of its own and only every minute or so.
    pub fn sample_disk(&self) {
        let (path, before) = {
            let usage = self.usage();
            match (&usage.disk_path, usage.disk_before) {
                (Some(path), Some(before)) => (path.clone(), before),
                _ => return,
            }
        };
        let grown = dir_size(&path).saturating_sub(before);
        self.grown.store(grown, Ordering::Relaxed);
    }

    pub fn disk_after(&self, bytes: u64) {
        self.usage().disk_after = Some(bytes);
    }

    /// The measures a completion carries; each is left out when unknown.
    pub fn report(&self) -> Value {
        let usage = self.usage();
        let mut report = serde_json::Map::new();
        if usage.first.is_some() {
            report.insert("peakMemoryBytes".into(), json!(usage.peak_rss));
            // The measures cover everything the run started, which is what
            // makes them fit to predict the next run from.
            report.insert("resourceScope".into(), json!(SCOPE_TREE));
            report.insert("peakProcessBytes".into(), json!(usage.peak_process));
            if usage.cores_at_peak > 0 {
                report.insert("coresAllowed".into(), json!(usage.cores_at_peak));
            }
        }
        if let (Some(first), Some(last)) = (usage.first, usage.last) {
            let wall = last.duration_since(first).as_secs_f64();
            if wall >= 0.01 {
                report.insert("cpuCores".into(), json!(usage.cpu.seconds() / wall));
            }
        }
        if let (Some(before), Some(after)) = (usage.disk_before, usage.disk_after) {
            report.insert(
                "diskGrowthBytes".into(),
                json!(after.saturating_sub(before)),
            );
        }
        Value::Object(report)
    }

    /// A completion body with this run's measures added.
    ///
    /// A failed run whose processes the kernel killed at the run's memory
    /// limit says so first: that is why it failed, whatever the agent made
    /// of a build that died under it. A run the memory guard stopped keeps
    /// that reason first instead (told by its `stop_kind`), since the server
    /// pins the first line as the note people read.
    pub fn attach(&self, mut body: Value) -> Value {
        let killed = self.oom_kills();
        if let (Some(body), Value::Object(report)) = (body.as_object_mut(), self.report()) {
            body.extend(report);
            if killed > 0 && body.get("status").and_then(Value::as_str) == Some("failed") {
                let was = body
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let error = if is_memory_stop(body.get("stop_kind")) {
                    format!("{was}\n{}", out_of_memory(killed))
                } else {
                    format!("{}\n{was}", out_of_memory(killed))
                };
                body.insert("error".into(), json!(error.trim_end()));
            }
        }
        body
    }
}

/// Why a run failed when the kernel killed its processes at its own limit.
pub fn out_of_memory(killed: u64) -> String {
    format!("out of memory: the kernel stopped {killed} of this run's processes at the run's memory limit")
}

/// What the host has, as probed now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Host {
    pub memory_total: u64,
    pub memory_available: u64,
    pub disk_total: u64,
    pub disk_available: u64,
    pub cores: f64,
}

fn memory() -> Option<(u64, u64)> {
    if let Ok(text) = fs::read_to_string("/proc/meminfo") {
        return parse_meminfo(&text);
    }
    let vm_stat = Command::new("vm_stat").output().ok()?;
    let available = parse_vm_stat(&String::from_utf8_lossy(&vm_stat.stdout))?;
    let total = Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8_lossy(&output.stdout).trim().parse().ok())?;
    Some((total, available))
}

fn disk(dir: &Path) -> Option<(u64, u64)> {
    let output = Command::new("df").arg("-Pk").arg(dir).output().ok()?;
    parse_df(&String::from_utf8_lossy(&output.stdout))
}

/// Memory, disk under `data_dir`, and cores; none when the host cannot say.
pub fn probe_host(data_dir: &Path) -> Option<Host> {
    let (memory_total, memory_available) = memory()?;
    let (disk_total, disk_available) = disk(data_dir)?;
    let cores = thread::available_parallelism()
        .map(|n| n.get() as f64)
        .unwrap_or(1.0);
    Some(Host {
        memory_total,
        memory_available,
        disk_total,
        disk_available,
        cores,
    })
}

/// What the host keeps for itself: 15% of memory (at least 1 GiB) and 10%
/// of the disk, between 5 and 10 GiB. A run never gets these. The disk share
/// is capped because 10% of a large disk is more than a host needs to keep
/// working, and on a mostly full one it left no room for a second run.
pub fn memory_reserve(host: &Host) -> u64 {
    (host.memory_total / 100 * 15).max(GIB)
}

pub fn disk_reserve(host: &Host) -> u64 {
    (host.disk_total / 10).clamp(5 * GIB, 10 * GIB)
}

/// The room for one more run, as the claim request carries it.
///
/// Memory: what is available, less the reserve, less what each live run is
/// still expected to grow into (its need beyond what it holds now). A host
/// already inside its reserve is under pressure, and says so: it takes no
/// new run at all. Disk: what is free, less the reserve, less what each live
/// run is still expected to write (its need beyond what its checkout grew
/// already, which `df` counts as used). Cores: the logical cores less each
/// live run's need. The idle room is what the runner would have with none of
/// its runs live, so the server can tell a run that fits only an idle runner.
pub fn capacity(host: &Host, live: &[LiveUse], max_runs: usize) -> Value {
    let memory_reserve = memory_reserve(host);
    let disk_reserve = disk_reserve(host);
    let memory = host
        .memory_available
        .saturating_sub(memory_reserve)
        .saturating_sub(
            live.iter()
                .map(|run| run.need.memory_bytes.saturating_sub(run.rss))
                .sum(),
        );
    let disk = host
        .disk_available
        .saturating_sub(disk_reserve)
        .saturating_sub(
            live.iter()
                .map(|run| run.need.disk_bytes.saturating_sub(run.grown))
                .sum(),
        );
    let cpu = host.cores - live.iter().map(|run| run.need.cpu_cores).sum::<f64>();
    let idle_memory = host
        .memory_available
        .saturating_add(live.iter().map(|run| run.rss).sum())
        .saturating_sub(memory_reserve);
    let idle_disk = host
        .disk_available
        .saturating_add(live.iter().map(|run| run.grown).sum())
        .saturating_sub(disk_reserve);
    json!({
        "memoryBytes": memory,
        "diskBytes": disk,
        "cpuCores": cpu,
        "maxRuns": max_runs,
        "running": live.len(),
        "heavy": live.iter().filter(|run| !run.need.light).count(),
        "pressure": host.memory_available < memory_reserve,
        "idleMemoryBytes": idle_memory,
        "idleDiskBytes": idle_disk,
        "hostMemoryBytes": host.memory_available,
        "hostDiskBytes": host.disk_available,
        "memoryReserveBytes": memory_reserve,
        "diskReserveBytes": disk_reserve,
    })
}

/// The size of everything under `path`, symlinks counted as themselves and
/// never followed; zero for a path that is not there.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        // `DirEntry::metadata` does not follow a symlink, so a link out of the
        // checkout costs its own few bytes, not its target's size.
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            total += dir_size(&entry.path());
        } else {
            total += metadata.len();
        }
    }
    total
}

#[cfg(test)]
#[path = "resources/tests/memory.rs"]
mod memory_tests;

#[cfg(test)]
#[path = "resources/tests/rank.rs"]
mod rank_tests;

#[cfg(test)]
#[path = "resources/tests/room.rs"]
mod room_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "resources/tests/grandchild.rs"]
mod grandchild;

#[cfg(all(test, target_os = "linux"))]
#[path = "resources/tests/session.rs"]
mod session_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::resources::grandchild;
    #[cfg(target_os = "linux")]
    use crate::shares::Groups;
    #[cfg(target_os = "linux")]
    use std::thread;
    use std::time::Duration;
    use std::{env, fs};

    fn member(pid: i64, ppid: i64, pgrp: i64, rss: u64) -> ProcessUse {
        ProcessUse {
            pid,
            start: pid as u64 * 10,
            ppid,
            pgrp,
            rss_bytes: rss,
            own_cpu_secs: 0.0,
            children_cpu_secs: 0.0,
        }
    }

    /// A harness starts each command in a group of its own. The compilers
    /// below it are the run's all the same, and a stranger's are not.
    #[test]
    fn a_run_is_everything_its_agent_started_whatever_group_it_is_in() {
        let all = [
            member(100, 50, 100, 1),   // the agent, leading its group
            member(101, 100, 100, 2),  // a helper in the agent's group
            member(200, 100, 200, 4),  // a shell the agent started in a new group
            member(201, 200, 200, 8),  // cargo below it
            member(202, 201, 200, 16), // rustc below that
            member(300, 50, 300, 32),  // another run's agent
            member(301, 300, 301, 64), // and its build
        ];
        let tree = tree_of(&all, 100, &HashSet::new());
        let pids: Vec<i64> = tree.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![100, 101, 200, 201, 202]);
        assert_eq!(tree.iter().map(|p| p.rss_bytes).sum::<u64>(), 31);
        // The agent's group alone, which is what was measured before.
        let group: u64 = all
            .iter()
            .filter(|p| p.pgrp == 100)
            .map(|p| p.rss_bytes)
            .sum();
        assert_eq!(group, 3);
    }

    /// A child is found whatever order the process table lists it in.
    #[test]
    fn a_child_listed_before_its_parent_is_still_found() {
        let all = [
            member(202, 201, 200, 16),
            member(201, 200, 200, 8),
            member(200, 100, 200, 4),
            member(100, 50, 100, 1),
        ];
        assert_eq!(tree_of(&all, 100, &HashSet::new()).len(), 4);
    }

    /// The shell that started a build exits and the build is handed to init:
    /// nothing links it to the agent any more, but an earlier sample saw it.
    #[test]
    fn a_process_seen_before_stays_the_runs_after_its_parent_exits() {
        let orphan = member(202, 1, 200, 16);
        let child = member(203, 202, 200, 32);
        let all = [member(100, 50, 100, 1), orphan, child];
        assert_eq!(tree_of(&all, 100, &HashSet::new()).len(), 1);
        let known = HashSet::from([(202, orphan.start)]);
        let tree = tree_of(&all, 100, &known);
        assert_eq!(tree.iter().map(|p| p.rss_bytes).sum::<u64>(), 49);
        // The pid handed out again to something else is not the run's.
        let reused = HashSet::from([(202, 1)]);
        assert_eq!(tree_of(&all, 100, &reused).len(), 1);
    }

    /// Init adopts strangers; being its child makes nothing part of a run.
    #[test]
    fn a_run_led_by_nothing_holds_nothing() {
        let all = [member(1, 0, 1, 1), member(7, 1, 7, 2)];
        assert!(tree_of(&all, 0, &HashSet::new()).is_empty());
        let known = HashSet::from([(1, 10)]);
        assert_eq!(tree_of(&all, 100, &known).len(), 1);
    }

    /// The meter remembers the run's processes and their groups between
    /// samples, and says its measures cover the whole tree.
    #[test]
    fn the_meter_keeps_the_groups_it_saw_and_reports_the_scope() {
        let meter = Meter::new(Need::DEFAULT);
        meter.observe(
            &[member(100, 50, 100, 5), member(200, 100, 200, 7)],
            Instant::now(),
        );
        assert_eq!(meter.groups(), vec![100, 200]);
        assert_eq!(meter.rss(), 12);
        let report = meter.report();
        assert_eq!(report["peakMemoryBytes"], 12);
        assert_eq!(report["resourceScope"], SCOPE_TREE);
    }

    /// A pause stops what the agent started and leaves the agent itself
    /// running; a resume lets it go on. Read from the kernel's process table.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_pause_stops_the_builds_and_not_the_agent() {
        use std::os::unix::process::CommandExt;
        let state = |pid: i64| -> Option<String> {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            Some(stat[stat.rfind(')')? + 2..].split(' ').next()?.to_string())
        };
        let mut command = Command::new("sleep");
        command.arg("30").process_group(0);
        grandchild::in_own_session(&mut command, "exec sleep 30");
        let mut agent = command.spawn().unwrap();
        let pgid = agent.id() as i64;
        let meter = Meter::new(Need::DEFAULT);
        meter.agent_is(pgid);
        let mut build = None;
        for _ in 0..100 {
            meter.sample(pgid);
            build = meter.groups().into_iter().find(|group| *group != pgid);
            if build.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let build = build.expect("the build's group was never seen");
        let wait_for = |pid: i64, want: &str| {
            for _ in 0..100 {
                if state(pid).as_deref() == Some(want) {
                    return true;
                }
                thread::sleep(Duration::from_millis(10));
            }
            false
        };
        meter.pause();
        let stopped = wait_for(build, "T");
        let agent_state = state(pgid);
        let paused_for = meter.paused_for();
        meter.resume();
        let going = wait_for(build, "S");
        for group in [pgid, build] {
            let _ = Command::new("kill")
                .args(["-9", &format!("-{group}")])
                .status();
        }
        let _ = agent.wait();
        assert!(stopped, "the build was not paused");
        assert_ne!(
            agent_state.as_deref(),
            Some("T"),
            "the agent was paused too"
        );
        assert!(paused_for.is_some());
        assert!(going, "the build did not go on");
        assert!(meter.paused_for().is_none());
    }

    /// Against the kernel's own control groups, which a test run does not
    /// have: `systemd-run --user --scope -p Delegate=yes` gives it some.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs a delegated control group"]
    fn a_run_in_a_real_group_is_limited_and_killed_alone() {
        use std::os::unix::process::CommandExt;
        let own = fs::read_to_string("/proc/self/cgroup").unwrap();
        let path = own
            .lines()
            .find_map(|line| line.strip_prefix("0::"))
            .unwrap();
        let base = Path::new("/sys/fs/cgroup").join(path.trim_start_matches('/'));
        let groups = Groups::adopt(&base).unwrap();
        // This test moved to the leaf with everything else in the scope.
        let now = fs::read_to_string("/proc/self/cgroup").unwrap();
        assert!(now.trim_end().ends_with("/main"), "{now}");

        let meter = Meter::new(Need::DEFAULT);
        meter.join(groups.for_run("test-run").unwrap());
        // A child that fills memory in a group of its own, as a build would.
        let mut command = Command::new("sleep");
        command.arg("30").process_group(0);
        grandchild::in_own_session(&mut command, "sleep 0.5; exec tail /dev/zero");
        let mut agent = command.spawn().unwrap();
        let pgid = agent.id() as i64;
        meter.sample(pgid);
        meter.limit(64 << 20, None);
        let run_dir = base.join("run-test-run");
        // With swap the kernel squeezes a run at its limit instead of killing
        // in it; no swap for this group, so the limit is the end.
        let _ = fs::write(run_dir.join("memory.swap.max"), "0");
        let read = |name: &str| fs::read_to_string(run_dir.join(name)).unwrap();
        assert_eq!(read("memory.max").trim(), (64u64 << 20).to_string());
        assert!(read("cgroup.procs")
            .lines()
            .any(|pid| pid == pgid.to_string()));
        let mut killed = 0;
        for _ in 0..200 {
            killed = meter.oom_kills();
            if killed > 0 {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        // The kernel took the run's process; the agent and this test go on.
        assert!(killed > 0, "nothing was killed at the limit");
        assert!(
            agent.try_wait().unwrap().is_none(),
            "the agent died with its build"
        );
        let body = meter.attach(serde_json::json!({"status": "failed", "error": "exit 1"}));
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .starts_with("out of memory:"),
            "{body}"
        );
        meter.close_group();
        let _ = agent.wait();
        assert!(!run_dir.exists(), "the run's group was left behind");
    }

    /// The real thing: a child that puts its own child in a new process
    /// group, as both harnesses do with the commands they run.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_grandchild_in_its_own_group_is_measured_with_the_run() {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new("sleep");
        command.arg("30").process_group(0);
        grandchild::in_own_session(&mut command, "exec sleep 30");
        let mut child = command.spawn().unwrap();
        let pgid = child.id() as i64;
        let meter = Meter::new(Need::DEFAULT);
        let mut groups = Vec::new();
        for _ in 0..100 {
            meter.sample(pgid);
            groups = meter.groups();
            if groups.len() >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        for group in &groups {
            let _ = Command::new("kill")
                .args(["-9", &format!("-{group}")])
                .status();
        }
        let _ = child.wait();
        assert!(groups.contains(&pgid), "{groups:?}");
        assert!(groups.len() >= 2, "only {groups:?} was seen");
    }

    #[test]
    fn a_proc_stat_line_names_its_group_cpu_and_memory() {
        // A command name with a space and a parenthesis in it.
        let line = "4242 (tokio (rt) 1) S 4200 4100 4100 0 -1 4194560 1200 0 0 0 250 50 30 20 20 0 8 0 123456 987654321 1000 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0";
        let process = parse_proc_stat(line, 4096, 100.0).unwrap();
        assert_eq!(process.pid, 4242);
        assert_eq!(process.start, 123456);
        assert_eq!(process.ppid, 4200);
        assert_eq!(process.pgrp, 4100);
        assert_eq!(process.rss_bytes, 1000 * 4096);
        assert_eq!(process.own_cpu_secs, 3.0);
        assert_eq!(process.children_cpu_secs, 0.5);
        assert_eq!(parse_proc_stat("garbage", 4096, 100.0), None);
    }

    #[test]
    fn meminfo_gives_total_and_available() {
        let text = "MemTotal:       16318412 kB\nMemFree:         1000000 kB\nMemAvailable:    8000000 kB\nBuffers:          100 kB\n";
        assert_eq!(
            parse_meminfo(text),
            Some((16_318_412 * 1024, 8_000_000 * 1024))
        );
        assert_eq!(parse_meminfo("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn vm_stat_counts_free_and_inactive_pages() {
        let text = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               10.\nPages active:                            500.\nPages inactive:                            5.\nPages speculative:                         7.\n";
        assert_eq!(parse_vm_stat(text), Some(15 * 16384));
    }

    #[test]
    fn ps_output_reads_on_linux_and_macos() {
        assert_eq!(parse_ps_time("00:00:01"), Some(1.0));
        assert_eq!(parse_ps_time("1-02:03:04"), Some(86_400.0 + 7_384.0));
        assert_eq!(parse_ps_time("0:01.50"), Some(1.5));
        assert_eq!(parse_ps_time("12:34"), Some(754.0));
        let text =
            "    1     0     1  1200 00:00:05\n  300     1   300  2048   0:02.50\nbroken line\n";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[1].pid, 300);
        assert_eq!(processes[1].pgrp, 300);
        assert_eq!(processes[1].rss_bytes, 2048 * 1024);
        assert_eq!(processes[1].own_cpu_secs, 2.5);
    }

    #[test]
    fn df_output_gives_total_and_available() {
        let text = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/sda1        199820316 173738436  15885416      92% /\n";
        assert_eq!(
            parse_df(text),
            Some((199_820_316 * 1024, 15_885_416 * 1024))
        );
        let spaced = "Filesystem 1024-blocks Used Available Capacity Mounted on\nmap auto home 100 40 60 40% /System/Volumes/Data/home dir\n";
        assert_eq!(parse_df(spaced), Some((100 * 1024, 60 * 1024)));
        assert_eq!(parse_df("Filesystem\n"), None);
    }

    fn process(pid: i64, ppid: i64, own: f64, children: f64) -> ProcessUse {
        ProcessUse {
            pid,
            start: 1,
            ppid,
            pgrp: 1,
            rss_bytes: 100,
            own_cpu_secs: own,
            children_cpu_secs: children,
        }
    }

    #[test]
    fn a_reaped_child_is_counted_once_and_an_orphan_is_kept() {
        let mut cpu = CpuTracker::default();
        cpu.observe(&[process(1, 0, 1.0, 0.0), process(2, 1, 4.0, 0.0)]);
        assert_eq!(cpu.seconds(), 5.0);
        // The parent reaped the child: its time moved into the parent's.
        cpu.observe(&[process(1, 0, 1.5, 5.0), process(3, 99, 2.0, 0.0)]);
        assert_eq!(cpu.seconds(), 8.5);
        // The orphan's parent is not in the group, so its time is kept.
        cpu.observe(&[process(1, 0, 2.0, 5.0)]);
        assert_eq!(cpu.seconds(), 9.0);
    }

    /// A child and its parent that exit between two samples: the grandparent
    /// reaped the parent, which had reaped the child, so both are in the
    /// grandparent's children time and neither counts again.
    #[test]
    fn a_reaped_subtree_is_counted_once() {
        let mut cpu = CpuTracker::default();
        cpu.observe(&[
            process(1, 0, 1.0, 0.0),
            process(2, 1, 2.0, 0.0),
            process(3, 2, 4.0, 0.0),
        ]);
        assert_eq!(cpu.seconds(), 7.0);
        cpu.observe(&[process(1, 0, 1.0, 6.5)]);
        assert_eq!(cpu.seconds(), 7.5);
    }

    /// A pid the system handed to a new process is a new process: it does
    /// not inherit the old one's time, and the old one's time is kept.
    #[test]
    fn a_reused_pid_starts_from_nothing() {
        let mut cpu = CpuTracker::default();
        cpu.observe(&[process(1, 0, 1.0, 0.0), process(2, 99, 9.0, 0.0)]);
        let reused = ProcessUse {
            start: 2,
            ..process(2, 99, 0.5, 0.0)
        };
        cpu.observe(&[process(1, 0, 1.0, 0.0), reused]);
        assert_eq!(cpu.seconds(), 10.5);
    }

    #[test]
    fn a_meter_reports_peak_memory_cores_and_growth() {
        let meter = Meter::new(Need::DEFAULT);
        assert_eq!(meter.report(), json!({}), "nothing measured, nothing said");
        let start = Instant::now();
        meter.observe(&[process(1, 0, 0.0, 0.0), process(2, 1, 0.0, 0.0)], start);
        meter.observe(&[process(1, 0, 3.0, 0.0)], start + Duration::from_secs(2));
        assert_eq!(meter.rss(), 100);
        meter.watch_disk(Path::new("/nonexistent"), 1_000);
        meter.disk_after(400);
        let body = meter.attach(json!({ "status": "succeeded" }));
        assert_eq!(body["status"], "succeeded");
        assert_eq!(body["peakMemoryBytes"], 200);
        assert_eq!(body["cpuCores"], 1.5);
        assert_eq!(body["diskGrowthBytes"], 0);
    }

    #[test]
    fn a_meter_walks_the_growth_of_its_checkout() {
        let dir = env::temp_dir().join(format!("hulahoop-grown-{}", uuid::Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("before"), [0u8; 40]).unwrap();
        let meter = Meter::new(Need::DEFAULT);
        meter.sample_disk();
        assert_eq!(meter.live_use().grown, 0, "nothing watched, nothing grown");
        meter.watch_disk(&dir, dir_size(&dir));
        fs::write(dir.join("built"), [0u8; 100]).unwrap();
        meter.sample_disk();
        assert_eq!(meter.live_use().grown, 100);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn capacity_keeps_the_reserve_and_room_for_live_runs() {
        let host = Host {
            memory_total: 16 * GIB,
            memory_available: 10 * GIB,
            disk_total: 100 * GIB,
            disk_available: 30 * GIB,
            cores: 8.0,
        };
        let live = [LiveUse {
            need: Need {
                memory_bytes: 3 * GIB,
                disk_bytes: 4 * GIB,
                cpu_cores: 1.5,
                max_cores: None,
                rank: Rank::UNRANKED,
                light: false,
            },
            rss: GIB,
            grown: GIB,
        }];
        let room = capacity(&host, &live, 4);
        let reserve = 16 * GIB / 100 * 15;
        assert_eq!(room["memoryBytes"], 10 * GIB - reserve - 2 * GIB);
        // The gigabyte the checkout grew is already used on the disk, so
        // only the rest of the need is kept for it.
        assert_eq!(room["diskBytes"], 30 * GIB - 10 * GIB - 3 * GIB);
        assert_eq!(room["cpuCores"], 6.5);
        assert_eq!(room["maxRuns"], 4);
        assert_eq!(room["running"], 1);
        assert_eq!(room["pressure"], false);
        // With the run gone, its memory and its checkout's growth come back.
        assert_eq!(room["idleMemoryBytes"], 11 * GIB - reserve);
        assert_eq!(room["idleDiskBytes"], 31 * GIB - 10 * GIB);
        // The raw figures let the server say what "free" means.
        assert_eq!(room["hostMemoryBytes"], 10 * GIB);
        assert_eq!(room["hostDiskBytes"], 30 * GIB);
        assert_eq!(room["memoryReserveBytes"], reserve);
        assert_eq!(room["diskReserveBytes"], disk_reserve(&host));

        // Inside the reserve the host is under pressure, and says so: a live
        // run that merely reserved the room is not the same thing.
        let pressed = Host {
            memory_available: GIB,
            ..host
        };
        assert_eq!(capacity(&pressed, &[], 4)["memoryBytes"], 0);
        assert_eq!(capacity(&pressed, &[], 4)["pressure"], true);
        let reserved = [LiveUse {
            need: Need {
                memory_bytes: 64 * GIB,
                ..live[0].need
            },
            ..live[0]
        }];
        let full = capacity(&host, &reserved, 4);
        assert_eq!(full["memoryBytes"], 0);
        assert_eq!(full["pressure"], false);

        // A big disk keeps 10 GiB, a small one 5 GiB.
        let big = Host {
            disk_total: 200 * GIB,
            ..host
        };
        assert_eq!(disk_reserve(&big), 10 * GIB);
        let small = Host {
            disk_total: 20 * GIB,
            ..host
        };
        assert_eq!(disk_reserve(&small), 5 * GIB);
    }

    #[test]
    fn a_claim_envelope_without_a_need_reserves_the_defaults() {
        assert_eq!(Need::from_envelope(&Value::Null), Need::DEFAULT);
        let need =
            Need::from_envelope(&json!({ "memoryBytes": 5, "diskBytes": 6, "cpuCores": 0.5 }));
        assert_eq!(
            need,
            Need {
                memory_bytes: 5,
                disk_bytes: 6,
                cpu_cores: 0.5,
                max_cores: None,
                rank: Rank::UNRANKED,
                light: false,
            }
        );
        // The limit on its cores travels with the need.
        let limited = Need::from_envelope(&json!({ "memoryBytes": 5, "maxCores": 5 }));
        assert_eq!(limited.max_cores, Some(5));
    }

    #[test]
    fn a_claim_envelope_carries_the_rank_and_an_older_one_is_unranked() {
        let need = Need::from_envelope(&json!({
            "memoryBytes": 1, "diskBytes": 2, "cpuCores": 1.0,
            "rank": { "tier": 1, "dueDay": 20000, "priority": 2, "queuedAtMs": 1234 }
        }));
        assert_eq!(
            need.rank,
            Rank {
                tier: 1,
                due_day: 20000,
                priority: 2,
                family: 1,
                queued_ms: 1234
            }
        );
        let none = Need::from_envelope(&json!({
            "memoryBytes": 1, "rank": { "tier": 0, "priority": 0, "queuedAtMs": 5 }
        }));
        assert_eq!(none.rank.due_day, u32::MAX, "no milestone date sorts last");
        let old = Need::from_envelope(&json!({ "memoryBytes": 1 }));
        assert_eq!(old.rank, Rank::UNRANKED);
        assert_eq!(Need::from_envelope(&Value::Null).rank, Rank::UNRANKED);
    }
}
