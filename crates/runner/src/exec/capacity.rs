//! Keeping the host alive: memory and disk guards, reclaiming idle checkouts,
//! and stopping runs when the host is short.

use super::*;
use crate::reclaim;
use crate::reclaim::Reclaimed;
use crate::resources;
use crate::resources::Host;
use crate::shares;
use crate::shares::{Groups, Guarded, MemoryGuard};
use std::fs;
use std::sync::{Mutex, OnceLock};
use std::time;
use std::time::{Duration, Instant};
use tokio::task;

/// How many heartbeats go by between two walks of a live run's checkout: the
/// walk is slow on a big checkout, and what it tells changes slowly.
pub(super) const DISK_SAMPLE_EVERY: u64 = 12;

/// Remove workspace directories that no run can still be using.
///
/// A runner that is killed mid-run leaves its clone behind, and nothing else knows
/// the directory is garbage. Six hours is longer than any wall clock the loop
/// allows, so a directory older than that belongs to no live run.
pub fn prune_workspace(data_dir: &Path) -> usize {
    const STALE_AFTER_SECS: u64 = 6 * 60 * 60;
    let root = data_dir.join("workspace");
    let mut pruned = 0;
    let Ok(projects) = fs::read_dir(&root) else {
        return 0;
    };
    for project in projects.flatten() {
        let Ok(issues) = fs::read_dir(project.path()) else {
            continue;
        };
        for issue in issues.flatten() {
            let Ok(runs) = fs::read_dir(issue.path()) else {
                continue;
            };
            for run in runs.flatten() {
                let stale = run
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > STALE_AFTER_SECS);
                if stale && fs::remove_dir_all(run.path()).is_ok() {
                    pruned += 1;
                }
            }
        }
    }
    pruned
}

/// Below this much room for one more run, idle checkouts are asked to give up
/// their build outputs. It is what the server assumes a run with no history
/// needs, so a fresh task can start.
pub(super) const RECLAIM_BELOW: u64 = 4 << 30;

/// How often a reclaim may run.
pub(super) const RECLAIM_EVERY: time::Duration = Duration::from_secs(5 * 60);

/// The same two limits once the disk is inside the host's reserve: act
/// sooner, and take from a checkout as soon as it has been quiet for a minute.
pub(super) const RECLAIM_EVERY_WHEN_LOW: time::Duration = Duration::from_secs(30);

pub(super) const RECLAIM_IDLE_FOR_WHEN_LOW: time::Duration = Duration::from_secs(60);

/// A reclaim that finished this recently counts as tried: if the disk is
/// still critically low after it, there was not enough to take.
pub(super) const RECLAIM_TRIED_WITHIN: time::Duration = Duration::from_secs(2 * 60);

/// At most one run is stopped for disk in this long.
pub(super) const STOP_EVERY: time::Duration = Duration::from_secs(60);

/// Kills what is left in a run's control group and removes it, when the run
/// is over however it ended.
pub(super) struct CloseGroupOnDrop(pub(super) Arc<Meter>);

impl Drop for CloseGroupOnDrop {
    fn drop(&mut self) {
        self.0.close_group();
    }
}

/// The memory guard takes one step in this long.
pub(super) const MEMORY_STEP_EVERY: time::Duration = Duration::from_secs(10);

/// The message of the only run, stopped for memory: what the host had, what
/// the run held and its largest process.
fn lone_stop_message(meter: &Meter, host: &Host, stalled: Option<f64>) -> String {
    let largest = meter.largest();
    memory_stop_lone(
        host.memory_available >> 20,
        host.memory_total >> 20,
        stalled,
        meter.held() >> 20,
        largest
            .as_ref()
            .map(|(name, bytes)| (name.as_str(), bytes >> 20)),
    )
}

/// The cores there are to share among runs: the ones the runner may use.
pub(super) fn host_cores() -> &'static [usize] {
    static CORES: OnceLock<Vec<usize>> = OnceLock::new();
    CORES.get_or_init(shares::own_cores)
}

/// The control groups the service was given, when it was given any.
pub(super) fn run_groups_root() -> Option<&'static Groups> {
    static GROUPS: OnceLock<Option<Groups>> = OnceLock::new();
    GROUPS.get_or_init(Groups::detect).as_ref()
}

/// Why a run the disk guard stopped ended, as its task shows it.
pub(super) const DISK_NEARLY_FULL: &str = "the disk is nearly full, so this run was stopped: its checkout had grown the most. Build outputs of idle tasks were removed first and it was not enough; free some space on the host, then retry.";

/// True while a reclaim is walking and removing in the background.
pub(super) static RECLAIMING: AtomicBool = AtomicBool::new(false);

/// When the last reclaim finished.
pub(super) static RECLAIM_FINISHED: Mutex<Option<Instant>> = Mutex::new(None);

/// What the disk guard should do now.
#[derive(Debug, PartialEq)]
pub(super) enum DiskGuard {
    /// There is more free than the host's reserve.
    Fine,
    /// A reclaim is under way; see what it frees.
    Wait,
    /// Inside the reserve: take build outputs from idle checkouts.
    Reclaim,
    /// Critically low after a reclaim: stop the live run at this index.
    Stop(usize),
}

/// Decides from one disk reading. `available` and `reserve` are bytes,
/// `grown` is how much each live run's checkout has grown, `reclaiming` says a
/// reclaim is running and `tried` that one finished a moment ago.
///
/// A run is stopped only as the last resort: the disk is below half the
/// reserve, reclaiming has been tried a moment ago, and a run is there to stop. The
/// one whose checkout grew most is the one filling the disk.
pub(super) fn disk_guard(
    available: u64,
    reserve: u64,
    grown: &[u64],
    reclaiming: bool,
    tried: bool,
) -> DiskGuard {
    if available >= reserve {
        return DiskGuard::Fine;
    }
    if reclaiming {
        return DiskGuard::Wait;
    }
    let critical = available < reserve / 2;
    let biggest = grown
        .iter()
        .enumerate()
        .filter(|(_, grown)| **grown > 0)
        .max_by_key(|(_, grown)| **grown)
        .map(|(index, _)| index);
    match biggest {
        Some(index) if critical && tried => DiskGuard::Stop(index),
        _ => DiskGuard::Reclaim,
    }
}

/// A checkout worked in more recently than this is left alone: a job without
/// the checkout's lock (a landing replay, opening a pull request) may still be
/// building in it.
pub(super) const RECLAIM_IDLE_FOR: time::Duration = Duration::from_secs(10 * 60);

/// Removes build outputs from checkouts nothing is working in, longest idle
/// first, until `want` bytes are free. A checkout a run or a cleanup holds is
/// skipped, and so is one worked in within `idle_for`. Code, jj state and
/// uncommitted work are never touched; the task rebuilds on its next turn.
pub fn reclaim_idle(data_dir: &Path, want: u64, idle_for: time::Duration) -> Vec<Reclaimed> {
    let mut done = Vec::new();
    let mut freed = 0;
    for (checkout, active) in reclaim::checkouts(data_dir) {
        if freed >= want {
            break;
        }
        if active.elapsed().is_ok_and(|idle| idle < idle_for) {
            continue;
        }
        let lock = checkout_lock(&checkout);
        let Ok(_held) = lock.try_lock() else {
            continue;
        };
        let reclaimed = reclaim::reclaim(&checkout);
        if reclaimed.paths.is_empty() {
            continue;
        }
        tracing::info!(
            checkout = %checkout.display(),
            freed_mb = reclaimed.freed >> 20,
            removed = ?reclaimed.paths.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
            "removed build outputs from an idle checkout"
        );
        freed += reclaimed.freed;
        done.push(reclaimed);
    }
    done
}

impl Executor {
    /// Short of memory, the lowest-ranked run's builds are paused so the
    /// others can finish; out of it, the lowest-ranked run is stopped and
    /// queued again, whichever started first, and the only run is stopped
    /// and handed to a person (see [`shares::memory_guard`]).
    /// One step at a time, with a wait between steps: what a step frees
    /// takes a moment to show.
    pub(super) fn guard_memory(&self, live: &[LiveRun], host: Option<&Host>) {
        static LAST_STEP: Mutex<Option<Instant>> = Mutex::new(None);
        let Some(host) = host.filter(|_| !live.is_empty()) else {
            return;
        };
        let order = shares::rank_order(&ranks_of(live.iter()));
        let runs: Vec<Guarded> = order
            .iter()
            .map(|&index| &live[index])
            .map(|run| Guarded {
                paused: run.watch.meter.paused_for(),
                stopping: run.is_finished()
                    || run.watch.is_out_of_memory()
                    || run.watch.is_out_of_disk()
                    || run.watch.is_stopped(),
            })
            .collect();
        let stalled = shares::memory_pressure();
        let step = shares::memory_guard(
            host.memory_available,
            resources::memory_reserve(host),
            stalled,
            &runs,
        );
        let (index, step) = match step {
            MemoryGuard::Fine => return,
            MemoryGuard::Pause(at) => (order[at], MemoryGuard::Pause(order[at])),
            MemoryGuard::Resume(at) => (order[at], MemoryGuard::Resume(order[at])),
            MemoryGuard::Stop(at) => (order[at], MemoryGuard::Stop(order[at])),
            MemoryGuard::StopLone(at) => (order[at], MemoryGuard::StopLone(order[at])),
        };
        let due = LAST_STEP
            .lock()
            .map(|mut last| {
                let due = last.is_none_or(|at| at.elapsed() >= MEMORY_STEP_EVERY);
                if due {
                    *last = Some(Instant::now());
                }
                due
            })
            .unwrap_or(false);
        if !due {
            return;
        }
        let free_mb = host.memory_available >> 20;
        let run = &live[index];
        log_memory_step(step, &run.run_id, free_mb, stalled);
        match step {
            MemoryGuard::Fine => {}
            MemoryGuard::Pause(_) => run.watch.meter.pause(),
            MemoryGuard::Resume(_) => run.watch.meter.resume(),
            MemoryGuard::Stop(_) => run
                .watch
                .stop_for_memory(StopKind::MemoryQueued, memory_stop_queued(free_mb, stalled)),
            MemoryGuard::StopLone(_) => run.watch.stop_for_memory(
                StopKind::MemoryLone,
                lone_stop_message(&run.watch.meter, host, stalled),
            ),
        }
    }

    /// Forgets the runs that are over. One whose task panicked never got to
    /// report, so it is reported failed here: otherwise its task would read as
    /// running until the server gave up on its heartbeat.
    pub(super) async fn reap(&self, live: &mut Vec<LiveRun>) {
        let mut index = 0;
        while index < live.len() {
            if !live[index].is_finished() {
                index += 1;
                continue;
            }
            let run = live.remove(index);
            let Err(error) = run.task.await else {
                continue;
            };
            if !error.is_panic() {
                continue;
            }
            tracing::error!(run_id = %run.run_id, "the run's task panicked");
            run.watch.stop();
            remove_scratch(&self.data_dir, &run.run_id);
            remove_run_home(&self.data_dir, &run.run_id);
            if !run.run_id.is_empty() {
                let _ = self
                    .post_completion(
                        &run.run_id,
                        run.watch.meter.attach(ended_before_agent(
                            StopKind::RunnerError,
                            "the runner failed while executing the run",
                        )),
                    )
                    .await;
            }
        }
    }

    /// Ends a run whose tools cannot be reached, before its agent started:
    /// the reason goes on the run's events and in its failed completion,
    /// which the server files as a failure of the host.
    pub(super) async fn stop_without_tools(
        &self,
        run_id: &str,
        watch: &RunWatch,
        error: &str,
    ) -> Result<()> {
        tracing::warn!(run_id, error, "the run's tools cannot be reached");
        self.client
            .event(run_id, "stderr", json!({ "line": error }))
            .await
            .ok();
        self.post_completion(
            run_id,
            watch
                .meter
                .attach(ended_before_agent(StopKind::ToolsUnreachable, error)),
        )
        .await
    }

    /// A job on a thread of its own: jobs block on jj, git, the dev shell and
    /// the harness, and the runtime's workers have to stay free for the
    /// heartbeats of every live run.
    /// Starts a reclaim in the background when there is less room than a
    /// fresh run needs. At most one runs at a time, and not more often than
    /// [`RECLAIM_EVERY`]: when nothing is left to take, asking again every
    /// tick would walk every checkout for nothing.
    ///
    /// `urgent` is how much to free when the disk is inside the host's
    /// reserve: then it may run more often, and a checkout only has to have
    /// been idle for a minute, so one whose run was stopped a moment ago gives its
    /// build outputs back.
    pub(super) fn reclaim_when_short(&self, room: u64, urgent: Option<u64>) {
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        if (urgent.is_none() && room >= RECLAIM_BELOW) || RECLAIMING.swap(true, Ordering::SeqCst) {
            return;
        }
        let every = if urgent.is_some() {
            RECLAIM_EVERY_WHEN_LOW
        } else {
            RECLAIM_EVERY
        };
        let due = LAST
            .lock()
            .map(|mut last| {
                let due = last.is_none_or(|at| at.elapsed() >= every);
                if due {
                    *last = Some(Instant::now());
                }
                due
            })
            .unwrap_or(false);
        if !due {
            RECLAIMING.store(false, Ordering::SeqCst);
            return;
        }
        let data_dir = self.data_dir.clone();
        let (want, idle_for) = match urgent {
            Some(want) => (want, RECLAIM_IDLE_FOR_WHEN_LOW),
            None => (RECLAIM_BELOW - room, RECLAIM_IDLE_FOR),
        };
        task::spawn_blocking(move || {
            let reclaimed = reclaim_idle(&data_dir, want, idle_for);
            if let Ok(mut finished) = RECLAIM_FINISHED.lock() {
                *finished = Some(Instant::now());
            }
            let freed: u64 = reclaimed.iter().map(|one| one.freed).sum();
            if reclaimed.is_empty() {
                tracing::warn!(
                    room_mb = room >> 20,
                    "the disk is short and no idle checkout has build outputs left to remove"
                );
            } else {
                tracing::info!(
                    freed_mb = freed >> 20,
                    checkouts = reclaimed.len(),
                    "reclaimed build outputs because the disk was short"
                );
            }
            RECLAIMING.store(false, Ordering::SeqCst);
        });
    }

    /// Watches the disk while runs are live. Inside the host's reserve it
    /// reclaims from idle checkouts first; when that has been tried and the
    /// disk is still critically low, it stops the run whose checkout grew
    /// most, with a reason, instead of letting whichever build writes next
    /// fail with "No space left on device".
    pub(super) fn guard_disk(&self, live: &[LiveRun]) {
        static LAST_STOP: Mutex<Option<Instant>> = Mutex::new(None);
        if live.is_empty() {
            return;
        }
        let Some(host) = resources::probe_host(&self.data_dir) else {
            return;
        };
        let reserve = resources::disk_reserve(&host);
        let grown: Vec<u64> = live
            .iter()
            .map(|run| {
                if run.watch.is_out_of_disk() {
                    0 // already asked to stop
                } else {
                    run.watch.meter.live_use().grown
                }
            })
            .collect();
        let tried = RECLAIM_FINISHED
            .lock()
            .ok()
            .and_then(|finished| *finished)
            .is_some_and(|at| at.elapsed() < RECLAIM_TRIED_WITHIN);
        let reclaiming = RECLAIMING.load(Ordering::SeqCst);
        match disk_guard(host.disk_available, reserve, &grown, reclaiming, tried) {
            DiskGuard::Fine | DiskGuard::Wait => {}
            DiskGuard::Reclaim => {
                let want = reserve.saturating_sub(host.disk_available) + RECLAIM_BELOW;
                self.reclaim_when_short(0, Some(want));
            }
            DiskGuard::Stop(index) => {
                // One at a time: the space a stopped run frees takes a moment
                // to show, and stopping a second run for it would be waste.
                let due = LAST_STOP
                    .lock()
                    .map(|mut last| {
                        let due = last.is_none_or(|at| at.elapsed() >= STOP_EVERY);
                        if due {
                            *last = Some(Instant::now());
                        }
                        due
                    })
                    .unwrap_or(false);
                if due {
                    let run = &live[index];
                    tracing::warn!(
                        run_id = %run.run_id,
                        free_mb = host.disk_available >> 20,
                        grown_mb = grown[index] >> 20,
                        "the disk is nearly full; stopping the run whose checkout grew most"
                    );
                    run.watch.stop_for_disk();
                }
            }
        }
    }
}
