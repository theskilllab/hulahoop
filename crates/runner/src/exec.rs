//! One tick of the loop: claim work, set up a checkout, run the agent, report.

use crate::adapter;
use crate::client::{Client, CompletionSent};
use crate::redact::Redactor;
use crate::resources::{dir_size, LiveUse, Meter, Need};
use crate::sandbox::{self, Confinement, Mode, TurnPaths};
use crate::tools::{self, RunTools};
use crate::vcs::{output_within, Kind, Vcs, NETWORK_TIMEOUT};
use anyhow::{anyhow, bail, Context, Result};
use hulahoop_core::credential::{Refresh, CLAUDE_CREDENTIALS_FILE, PI_AUTH_FILE};
use hulahoop_core::{contract, github_api, slugify, Adapter};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Cheap to clone: a run executes on its own task with its own copy, beside
/// the loop that keeps claiming work.
#[derive(Clone)]
pub struct Executor {
    client: Client,
    data_dir: PathBuf,
}

/// A run executing beside the loop: its task, and what the loop reads to tell
/// how much room the run still needs.
pub struct LiveRun {
    run_id: String,
    task: tokio::task::JoinHandle<()>,
    watch: Arc<RunWatch>,
}

impl LiveRun {
    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }
}

/// The ranks the server gave `live` runs when it claimed them, in the order
/// given.
fn ranks_of<'a>(live: impl Iterator<Item = &'a LiveRun>) -> Vec<crate::resources::Rank> {
    live.map(|run| run.watch.meter.need.rank).collect()
}

/// One live run as its work, its keepalive and the loop share it: what it
/// uses, the process group working for it now (the agent, `just setup`,
/// `just fmt`), and whether the server has stopped it.
pub struct RunWatch {
    meter: Arc<Meter>,
    group: AtomicI64,
    stopped: AtomicBool,
    /// The runner chose this run to stop because the disk is nearly full.
    /// Unlike `stopped`, the server does not know yet: the run reports it.
    disk_full: AtomicBool,
    /// The runner chose this run to stop because the host is nearly out of
    /// memory. The run reports it, and the server queues it again.
    memory_short: AtomicBool,
}

impl RunWatch {
    fn new(meter: Arc<Meter>) -> Arc<RunWatch> {
        Arc::new(RunWatch {
            meter,
            group: AtomicI64::new(0),
            stopped: AtomicBool::new(false),
            disk_full: AtomicBool::new(false),
            memory_short: AtomicBool::new(false),
        })
    }

    /// Asks the run to end because the disk is nearly full. The agent's loop
    /// sees this on its next heartbeat, kills the agent and reports why.
    fn stop_for_disk(&self) {
        self.disk_full.store(true, Ordering::SeqCst);
    }

    fn is_out_of_disk(&self) -> bool {
        self.disk_full.load(Ordering::SeqCst)
    }

    /// Asks the run to end because the host is nearly out of memory. A paused
    /// run is let go first, or it would never hear it.
    fn stop_for_memory(&self) {
        self.memory_short.store(true, Ordering::SeqCst);
        self.meter.resume();
    }

    fn is_out_of_memory(&self) -> bool {
        self.memory_short.load(Ordering::SeqCst)
    }

    /// `pgid` now works for the run. A run already stopped stops it too.
    fn enter(&self, pgid: i64) {
        self.group.store(pgid, Ordering::SeqCst);
        if self.is_stopped() {
            self.kill_apart(pgid);
        }
    }

    /// Kills the run's processes on a thread of its own: the agent's group
    /// and every group the commands it started are in.
    fn kill_apart(&self, pgid: i64) {
        let groups = run_groups(pgid, &self.meter.groups());
        std::thread::spawn(move || kill_groups(&groups));
    }

    fn leave(&self) {
        self.group.store(0, Ordering::SeqCst);
    }

    /// The server cancelled the run or declared it dead: whatever works for
    /// it is killed, and the run goes no further. Never reported: the server
    /// has already recorded how it ended.
    fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let group = self.group.load(Ordering::SeqCst);
        if group > 0 {
            self.kill_apart(group);
        }
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// An error that ends the run's work once the server has stopped it.
    fn go_on(&self) -> Result<()> {
        if self.is_stopped() {
            bail!("the server stopped the run");
        }
        Ok(())
    }
}

/// Whether a run in this state is over for the server, so its runner stops.
fn run_is_over(status: &str) -> bool {
    !matches!(status, "running" | "queued")
}

/// Aborts the task when dropped, so a run that panics does not leave its
/// keepalive heartbeating for it forever.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// How many heartbeats go by between two walks of a live run's checkout: the
/// walk is slow on a big checkout, and what it tells changes slowly.
const DISK_SAMPLE_EVERY: u64 = 12;

/// The turn's plan: `plan.md` in the artifact directory, when it is there, not
/// blank and not oversized.
fn read_plan(artifact_dir: &Path) -> Option<String> {
    let path = artifact_dir.join("plan.md");
    if std::fs::metadata(&path).ok()?.len() > hulahoop_core::COMPLETION_PLAN_LIMIT as u64 {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

#[derive(Default)]
struct Outcome {
    exit_code: Option<i64>,
    timed_out: bool,
    final_text: String,
    /// Whether the turn was asked once more for the tool call it owed.
    reminded: bool,
    lines: Vec<String>,
    error: Option<String>,
}

impl Executor {
    pub fn new(client: Client, data_dir: PathBuf) -> Self {
        Executor { client, data_dir }
    }

    /// Claim at most one piece of work per tick. A job runs here, one at a
    /// time as always; a run starts on its own task and the loop goes on, so
    /// several runs share the host while it has room for them.
    ///
    /// Each claim carries the room left for one more run, so the server hands
    /// out only a run that fits. A host that cannot say how much room it has
    /// claims as before. Either way the runner never has more than
    /// `max_runs` live: with every slot taken it claims nothing, and only
    /// tells the server how the host is doing.
    pub async fn tick(
        &self,
        runner_id: &str,
        live: &mut Vec<LiveRun>,
        max_runs: usize,
    ) -> Result<bool> {
        if let Some(job) = self.client.claim_job(false).await? {
            self.run_job_apart(job).await?;
            return Ok(true);
        }
        self.reap(live).await;
        let used: Vec<LiveUse> = live.iter().map(|run| run.watch.meter.live_use()).collect();
        let host = crate::resources::probe_host(&self.data_dir);
        let capacity = host
            .as_ref()
            .map(|host| crate::resources::capacity(host, &used, max_runs));
        // Short of room for one more run: idle checkouts give up what they
        // built before the server has to keep a run waiting, and before a
        // live build runs the disk out.
        if let Some(room) = capacity.as_ref().and_then(|c| c["diskBytes"].as_u64()) {
            self.reclaim_when_short(room, None);
        }
        self.guard_disk(live);
        self.share(live, host.as_ref());
        self.guard_memory(live, host.as_ref());
        let capacity = capacity.map(|mut capacity| {
            let cores = host_cores().len() as f64;
            capacity["shareCores"] = json!(cores / (live.len() + 1) as f64);
            capacity["paused"] = json!(live
                .iter()
                .filter(|run| run.watch.meter.paused_for().is_some())
                .count());
            capacity
        });
        if live.len() >= max_runs {
            if let Some(capacity) = capacity {
                if let Err(error) = self.client.report_capacity(capacity).await {
                    tracing::debug!(%error, "could not report the runner's capacity");
                }
            }
            return Ok(false);
        }
        let Some(envelope) = self.client.claim_run(runner_id, capacity).await? else {
            return Ok(false);
        };
        let run_id = envelope["run"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let watch = RunWatch::new(Meter::new(Need::from_envelope(&envelope["need"])));
        if let Some(group) = run_groups_root().and_then(|groups| groups.for_run(&run_id)) {
            watch.meter.join(group);
        }
        let executor = self.clone();
        let task_watch = watch.clone();
        // A run spends long stretches in blocking calls (jj, `just setup`, the
        // checkout walk), so it gets a thread of its own instead of a runtime
        // worker: several runs at once must not starve the loop or each
        // other's heartbeats.
        let task = tokio::task::spawn_blocking(move || {
            tokio::runtime::Handle::current().block_on(async move {
                if let Err(error) = executor.run_run(envelope, task_watch).await {
                    tracing::warn!(%error, "run ended with an error");
                }
            })
        });
        live.push(LiveRun {
            run_id,
            task,
            watch,
        });
        // The run that just joined takes its share before it starts a build.
        self.share(live, host.as_ref());
        Ok(true)
    }

    /// Splits the host among the live runs, best ranked first: an even share
    /// of the cores each, the larger ones to the better ranked, and where runs have control groups, the memory limits
    /// that go with what the others hold now. Redone on every tick, so a run
    /// that ends gives its share back within a moment.
    fn share(&self, live: &[LiveRun], host: Option<&crate::resources::Host>) {
        let mut going: Vec<&LiveRun> = live.iter().filter(|run| !run.is_finished()).collect();
        let order = crate::shares::rank_order(&ranks_of(going.iter().copied()));
        going = order.into_iter().map(|index| going[index]).collect();
        let limits: Vec<Option<usize>> = going
            .iter()
            .map(|run| run.watch.meter.max_cores())
            .collect();
        let shares = crate::shares::core_shares(host_cores(), &limits);
        for (run, cores) in going.iter().zip(&shares) {
            if run.watch.meter.set_cores(cores) {
                tracing::info!(
                    run_id = %run.run_id,
                    cores = cores.len(),
                    runs = going.len(),
                    "the run's share of the cores changed"
                );
                run.watch.meter.refresh();
            }
        }
        let (Some(_), Some(host)) = (run_groups_root(), host) else {
            return;
        };
        let reserve = crate::resources::memory_reserve(host);
        let held: Vec<u64> = going.iter().map(|run| run.watch.meter.rss()).collect();
        let total: u64 = held.iter().sum();
        let soft = crate::shares::has_swap()
            .then(|| crate::shares::soft_limit(host.memory_total, reserve, going.len()));
        for (run, own) in going.iter().zip(&held) {
            let hard = crate::shares::hard_limit(host.memory_total, reserve, *own, total - own);
            run.watch.meter.limit(hard, soft);
        }
    }

    /// Short of memory, the lowest-ranked run's builds are paused so the
    /// others can finish; nearly out, the lowest-ranked run is stopped and
    /// queued again, whichever started first.
    /// One step at a time, with a wait between steps: what a step frees
    /// takes a moment to show.
    fn guard_memory(&self, live: &[LiveRun], host: Option<&crate::resources::Host>) {
        static LAST_STEP: std::sync::Mutex<Option<std::time::Instant>> =
            std::sync::Mutex::new(None);
        let Some(host) = host.filter(|_| !live.is_empty()) else {
            return;
        };
        let order = crate::shares::rank_order(&ranks_of(live.iter()));
        let runs: Vec<crate::shares::Guarded> = order
            .iter()
            .map(|&index| &live[index])
            .map(|run| crate::shares::Guarded {
                paused: run.watch.meter.paused_for(),
                stopping: run.is_finished()
                    || run.watch.is_out_of_memory()
                    || run.watch.is_out_of_disk()
                    || run.watch.is_stopped(),
            })
            .collect();
        let step = crate::shares::memory_guard(
            host.memory_available,
            crate::resources::memory_reserve(host),
            crate::shares::memory_pressure(),
            &runs,
        );
        let step = match step {
            crate::shares::MemoryGuard::Fine => return,
            crate::shares::MemoryGuard::Pause(at) => crate::shares::MemoryGuard::Pause(order[at]),
            crate::shares::MemoryGuard::Resume(at) => crate::shares::MemoryGuard::Resume(order[at]),
            crate::shares::MemoryGuard::Stop(at) => crate::shares::MemoryGuard::Stop(order[at]),
        };
        let due = LAST_STEP
            .lock()
            .map(|mut last| {
                let due = last.is_none_or(|at| at.elapsed() >= MEMORY_STEP_EVERY);
                if due {
                    *last = Some(std::time::Instant::now());
                }
                due
            })
            .unwrap_or(false);
        if !due {
            return;
        }
        let free_mb = host.memory_available >> 20;
        match step {
            crate::shares::MemoryGuard::Fine => {}
            crate::shares::MemoryGuard::Pause(index) => {
                tracing::warn!(run_id = %live[index].run_id, free_mb, "the host is short of memory; pausing the lowest-ranked run's builds so the others can finish");
                live[index].watch.meter.pause();
            }
            crate::shares::MemoryGuard::Resume(index) => {
                tracing::info!(run_id = %live[index].run_id, free_mb, "there is memory again; the paused run goes on");
                live[index].watch.meter.resume();
            }
            crate::shares::MemoryGuard::Stop(index) => {
                tracing::warn!(run_id = %live[index].run_id, free_mb, "the host is nearly out of memory; stopping the lowest-ranked run, which is queued again");
                live[index].watch.stop_for_memory();
            }
        }
    }

    /// Forgets the runs that are over. One whose task panicked never got to
    /// report, so it is reported failed here: otherwise its task would read as
    /// running until the server gave up on its heartbeat.
    async fn reap(&self, live: &mut Vec<LiveRun>) {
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
                        run.watch.meter.attach(json!({
                            "status": "failed",
                            "error": "the runner failed while executing the run",
                        })),
                    )
                    .await;
            }
        }
    }

    /// Posts a run's completion, trimmed to the limits the server's route is
    /// built for. A completion still refused as too large is posted once more
    /// in minimal form, so the run's end is never lost to the size of the rest.
    pub async fn post_completion(&self, run_id: &str, completion: Value) -> Result<()> {
        let trimmed = trim_completion(completion);
        if self.client.complete_run(run_id, &trimmed).await? == CompletionSent::Sent {
            return Ok(());
        }
        tracing::warn!(
            run_id,
            "completion refused as too large, posting a minimal one"
        );
        match self
            .client
            .complete_run(run_id, &minimal_completion(&trimmed))
            .await?
        {
            CompletionSent::Sent => Ok(()),
            CompletionSent::TooLarge => Err(anyhow!(
                "the server refused even the minimal completion of run {run_id} as too large"
            )),
        }
    }

    /// Hulahoop's tools for a run: the endpoint checked with the run token,
    /// then the settings and the skill written into `home`, which must be
    /// seeded already. `Ok(None)` for a fake run the server handed no token:
    /// it runs as it always has. The inner `Err` is the run's error text when
    /// the tools cannot be reached; the agent must then not be started.
    async fn prepare_tools(
        &self,
        spec: &Value,
        adapter: Adapter,
        home: &Path,
    ) -> Result<std::result::Result<Option<RunTools>, String>> {
        let given = |key: &str| spec[key].as_str().filter(|value| !value.is_empty());
        let (url, token, skill) = (given("mcp_url"), given("mcp_token"), given("tools_skill"));
        if adapter == Adapter::Fake && token.is_none() {
            return Ok(Ok(None));
        }
        let (Some(url), Some(token)) = (url, token) else {
            return Ok(Err(tools::unreachable_error(
                "the server handed this run no address or token for them",
            )));
        };
        if let Err(reason) = tools::check(self.client.http(), url, token).await {
            return Ok(Err(tools::unreachable_error(&reason)));
        }
        let Some(skill) = skill else {
            return Ok(Err(tools::unreachable_error(
                "the server sent no guidance for them",
            )));
        };
        Ok(Ok(Some(tools::write(home, adapter, url, skill)?)))
    }

    /// Ends a run whose tools cannot be reached, before its agent started:
    /// the reason goes on the run's events and in its failed completion,
    /// which the server files as a failure of the host.
    async fn stop_without_tools(&self, run_id: &str, watch: &RunWatch, error: &str) -> Result<()> {
        tracing::warn!(run_id, error, "the run's tools cannot be reached");
        self.client
            .event(run_id, "stderr", json!({ "line": error }))
            .await
            .ok();
        self.post_completion(
            run_id,
            watch
                .meter
                .attach(json!({ "status": "failed", "error": error })),
        )
        .await
    }

    /// A second runner lane answers questions while a long agent run is active.
    /// Lumi never edits a checkout, so it can share the data directory safely.
    pub async fn tick_lumi(&self) -> Result<bool> {
        if let Some(job) = self.client.claim_job(true).await? {
            self.run_job_apart(job).await?;
            return Ok(true);
        }
        Ok(false)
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
    /// been idle for a minute, so one whose run was just stopped gives its
    /// build outputs back.
    fn reclaim_when_short(&self, room: u64, urgent: Option<u64>) {
        static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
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
                    *last = Some(std::time::Instant::now());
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
        tokio::task::spawn_blocking(move || {
            let reclaimed = reclaim_idle(&data_dir, want, idle_for);
            if let Ok(mut finished) = RECLAIM_FINISHED.lock() {
                *finished = Some(std::time::Instant::now());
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
    fn guard_disk(&self, live: &[LiveRun]) {
        static LAST_STOP: std::sync::Mutex<Option<std::time::Instant>> =
            std::sync::Mutex::new(None);
        if live.is_empty() {
            return;
        }
        let Some(host) = crate::resources::probe_host(&self.data_dir) else {
            return;
        };
        let reserve = crate::resources::disk_reserve(&host);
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
                            *last = Some(std::time::Instant::now());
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

    async fn run_job_apart(&self, job: Value) -> Result<()> {
        let executor = self.clone();
        tokio::task::spawn_blocking(move || {
            tokio::runtime::Handle::current().block_on(executor.run_job(job))
        })
        .await
        .map_err(|error| anyhow!("the job's task failed: {error}"))?
    }

    async fn run_run(&self, mut envelope: Value, watch: Arc<RunWatch>) -> Result<()> {
        // The agent reaches MCP at the address this runner reaches the server.
        envelope["spec"]["mcp_url"] = json!(self.client.mcp_url());
        let run = &envelope["run"];
        let spec = &envelope["spec"];
        let run_id = run["id"].as_str().context("run has no id")?.to_string();
        // The agent heartbeats while it works. Before it starts the run still
        // has to look alive: it may be fetching, waiting its turn at a mirror
        // another run is changing, or in `just setup`, and the server reaps a
        // run that stays silent for half a minute. The reply says when the
        // server has stopped the run, cancelled or declared dead, and then
        // whatever works for it is killed.
        // However the run ends, nothing of it is left in its control group.
        let _group = CloseGroupOnDrop(watch.meter.clone());
        let keepalive = AbortOnDrop(self.keepalive(&run_id, watch.clone()));
        let result = self.execute_run(&run_id, spec, &watch).await;
        drop(keepalive);
        watch.meter.stopped();
        // A repo-less run's scratch directory is private to the run and goes the
        // moment it is over, whatever the outcome; its artifacts stay under
        // runs/<id>/ like any other run's. So does its harness home.
        if is_repo_less(spec) {
            remove_scratch(&self.data_dir, &run_id);
        }
        remove_run_home(&self.data_dir, &run_id);
        if watch.is_stopped() {
            tracing::info!(run_id, "the server stopped the run, so the runner did too");
            return Ok(());
        }
        if let Err(error) = &result {
            tracing::error!(%error, run_id, "run failed to execute");
            let _ = self
                .post_completion(
                    &run_id,
                    watch.meter.attach(json!({
                        "status": "failed",
                        "error": format!("the runner could not execute the run: {error}"),
                    })),
                )
                .await;
        }
        result.map(|_| ())
    }

    /// Heartbeats for the run while it lives, stops it once the server says
    /// it is over, and now and then walks its checkout for the room it took.
    fn keepalive(&self, run_id: &str, watch: Arc<RunWatch>) -> tokio::task::JoinHandle<()> {
        let (client, run_id) = (self.client.clone(), run_id.to_string());
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(
                hulahoop_core::HEARTBEAT_INTERVAL_SECS as u64,
            ));
            let mut beats = 0u64;
            loop {
                every.tick().await;
                if let Ok(Some(status)) = client.heartbeat(&run_id, None, None).await {
                    if run_is_over(&status) {
                        tracing::info!(run_id, %status, "the server stopped the run");
                        watch.stop();
                    }
                }
                beats += 1;
                if beats.is_multiple_of(DISK_SAMPLE_EVERY) {
                    let meter = watch.meter.clone();
                    let _ = tokio::task::spawn_blocking(move || meter.sample_disk()).await;
                }
            }
        })
    }

    /// A run on a task with no repository: an empty scratch directory, the
    /// agent, and its closing message. No repository, lock, clone, workspace,
    /// setup, checks, diff, commit or push — there is nothing to change but the
    /// answer.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn execute_scratch_run(
        &self,
        run_id: &str,
        spec: &Value,
        watch: &RunWatch,
    ) -> Result<()> {
        let meter = &watch.meter;
        let adapter = Adapter::parse(spec["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter in spec"))?;
        let scratch = prepare_scratch(&self.data_dir, run_id)?;
        // The scratch directory starts empty, so all of it is the run's.
        meter.watch_disk(&scratch, 0);
        let artifact_dir = PathBuf::from(spec["artifact_dir"].as_str().unwrap_or_default());
        std::fs::create_dir_all(&artifact_dir)?;
        let model = spec["model"].as_str().unwrap_or_default().to_string();
        let system_prompt = spec["prompt"].as_str().unwrap_or_default().to_string();
        let input_path = PathBuf::from(spec["input_path"].as_str().unwrap_or_default());
        let wall_clock = spec["timeout_minutes"]
            .as_i64()
            .unwrap_or(hulahoop_core::AGENT_WALL_CLOCK_MINUTES);

        self.client
            .event(
                run_id,
                "checkout",
                json!({ "path": scratch, "scratch": true }),
            )
            .await
            .ok();

        self.prepare_references(run_id, spec).await;
        // The run has a home of its own, gone with the run; its login files
        // go however this function ends, after the hand-back has read them.
        let home = run_home(&self.data_dir, run_id)?;
        let confine = confinement(
            spec,
            &TurnPaths {
                workdir: &scratch,
                home: &home,
                artifact_dir: &artifact_dir,
                mirror: None,
                cache: None,
            },
            &self.data_dir,
        )?;
        let login = LoginFiles::new(spec, &home);
        let env = agent_env(spec, &scratch, &self.data_dir, &home, confine.as_ref())?;
        let host_login = HostLogin::take(
            spec,
            &home,
            &login_cache(spec, &self.data_dir),
            host_home().as_deref(),
        );
        let run_tools = match self.prepare_tools(spec, adapter, &home).await? {
            Ok(run_tools) => run_tools,
            Err(error) => return self.stop_without_tools(run_id, watch, &error).await,
        };
        let redactor = Redactor::new(spec, &env);
        self.write_skills(spec, &scratch)?;
        write_memories(spec, &scratch)?;
        let agent_name = spec["agent_name"].as_str().unwrap_or_default();
        let message = adapter::scratch_message_for(agent_name, &input_path, &scratch);
        let prompt_file = adapter::write_system_prompt(&artifact_dir, &system_prompt)?;
        let session = adapter::Session {
            id: run_id,
            home: &home,
            pass: adapter::Pass::First,
        };
        let invocation = adapter::invocation(
            adapter,
            &model,
            &prompt_file,
            &message,
            run_tools.as_ref(),
            run_tools.as_ref().map(|_| &session),
        )?;
        let (invocation, confine) = confine_invocation(invocation, confine)?;
        let started = Instant::now();
        let mut outcome = self
            .spawn_and_stream(
                run_id,
                &scratch,
                &artifact_dir,
                &invocation,
                &system_prompt,
                &message,
                &env,
                wall_clock,
                None,
                &redactor,
                watch,
                confine.as_ref(),
            )
            .await;
        // The reminder pass needs the login files, so it comes before they go.
        if let (Ok(outcome), Some(tools)) = (outcome.as_mut(), run_tools.as_ref()) {
            let pass = ReminderPass {
                adapter,
                model: &model,
                prompt_file: &prompt_file,
                tools,
                mcp_url: spec["mcp_url"].as_str().unwrap_or_default(),
                mcp_token: spec["mcp_token"].as_str().unwrap_or_default(),
                home: &home,
                first: &invocation,
                workdir: &scratch,
                artifact_dir: &artifact_dir,
                system_prompt: &system_prompt,
                env: &env,
                redactor: &redactor,
                confine: confine.as_ref(),
                wall_clock_minutes: wall_clock,
                started,
                changed: false,
            };
            self.remind_if_owed(run_id, watch, outcome, pass).await;
        }
        self.hand_back(&format!("runs/{run_id}"), spec, &home).await;
        if let Some(host_login) = &host_login {
            host_login.keep(&home);
        }
        drop(login);
        let outcome = outcome?;
        watch.go_on()?;
        meter.disk_after(dir_size(&scratch));

        let artifact_limit_hit = dir_size(&artifact_dir) > hulahoop_core::ARTIFACT_LIMIT_BYTES;
        self.post_completion(
            run_id,
            meter.attach(json!({
                "status": run_status(&outcome),
                "exit_code": outcome.exit_code,
                "error": outcome.error,
                "diff": "",
                "changed_paths": Vec::<String>::new(),
                "commit": Value::Null,
                "body": outcome.final_text,
                "reminded": outcome.reminded,
                "plan": read_plan(&artifact_dir),
                "artifact_limit_hit": artifact_limit_hit,
                "transcript": transcript_tail(&outcome),
                "sandbox": sandbox_report(confine.as_ref()),
            })),
        )
        .await?;
        Ok(())
    }

    /// Brings every reference copy of the run's project onto its repository's
    /// newest base, fetching (or cloning) each sibling's mirror first. A copy
    /// that cannot be prepared never fails the run: the `references` event says
    /// which were made and which were not.
    async fn prepare_references(&self, run_id: &str, spec: &Value) {
        let Some(entries) = spec["project_repos"].as_array().filter(|e| !e.is_empty()) else {
            return;
        };
        let (mut ready, mut failed) = (Vec::new(), Vec::new());
        for entry in entries {
            let name = entry["name"].as_str().unwrap_or_default();
            match self.prepare_reference(entry).await {
                Ok(()) => ready.push(json!(name)),
                Err(error) => {
                    tracing::warn!(run_id, repo = name, "no reference copy: {error:#}");
                    failed.push(json!({ "name": name, "error": format!("{error:#}") }));
                }
            }
        }
        self.client
            .event(
                run_id,
                "references",
                json!({ "ready": ready, "failed": failed }),
            )
            .await
            .ok();
    }

    /// One repository's reference copy, on its newest base.
    async fn prepare_reference(&self, entry: &Value) -> Result<()> {
        let id = entry["repo_id"]
            .as_str()
            .and_then(|raw| uuid::Uuid::parse_str(raw).ok())
            .context("the entry names no repository")?;
        // The run's own mirror was fetched a moment ago.
        let mirror = if entry["own"].as_bool() == Some(true) {
            PathBuf::from(entry["repo_path"].as_str().unwrap_or_default())
        } else {
            host_repository(entry).await?
        };
        let lock = mirror_lock(&mirror);
        let _turn = lock.lock().await;
        let vcs = Vcs::detect(&mirror)?;
        vcs.ensure_vcs()?;
        let bookmark = entry["base_bookmark"].as_str().unwrap_or("main");
        let revision = vcs
            .newest_base(bookmark)
            .with_context(|| format!("bookmark {bookmark} does not exist in the repository"))?;
        vcs.refresh_reference(&contract::reference_dir(&self.data_dir, &id), &revision)
    }

    async fn execute_run(&self, run_id: &str, spec: &Value, watch: &RunWatch) -> Result<()> {
        if is_repo_less(spec) {
            return self.execute_scratch_run(run_id, spec, watch).await;
        }
        let repo_path = host_repository(spec).await?;
        self.prepare_references(run_id, spec).await;
        let checkout = owned_checkout(
            &self.data_dir,
            &spec["checkout_project_id"],
            &spec["issue_id"],
        )?;
        // One run at a time in a task's checkout. The server allows one live
        // run per task, but a run it has just cancelled or declared dead may
        // still be finishing here, and a cleanup must not delete the checkout
        // under a run; both wait for this.
        let checkout_lock = checkout_lock(&checkout);
        let _in_checkout = checkout_lock.lock().await;
        // The checkout is a workspace of the mirror, so the mirror stays while
        // the run lasts: forgetting it waits.
        let mirror_use = mirror_use(&repo_path);
        let _using_mirror = mirror_use.read().await;
        watch.go_on()?;
        let mut scaffold = None;
        let result = self
            .turn_in_checkout(run_id, spec, watch, &repo_path, &checkout, &mut scaffold)
            .await;
        // A turn that failed on the way still leaves its scaffolding merge
        // behind; it goes before the run is reported failed.
        if let Some(merge) = scaffold.take() {
            let lock = mirror_lock(&repo_path);
            let _turn = lock.lock().await;
            if let Ok(mirror) = Vcs::detect(&repo_path) {
                let _ = mirror.abandon(&merge);
            }
        }
        result
    }

    /// One turn in the task's checkout, with the checkout to itself. The
    /// carried turn's scaffolding merge is left in `scaffold` until it is
    /// abandoned, so the caller abandons it on a path out that did not.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn turn_in_checkout(
        &self,
        run_id: &str,
        spec: &Value,
        watch: &RunWatch,
        repo_path: &Path,
        checkout: &Path,
        scaffold: &mut Option<String>,
    ) -> Result<()> {
        let meter = &watch.meter;
        let (repo_path, checkout) = (repo_path.to_path_buf(), checkout.to_path_buf());
        let adapter = Adapter::parse(spec["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter in spec"))?;
        let artifact_dir = PathBuf::from(spec["artifact_dir"].as_str().unwrap_or_default());
        std::fs::create_dir_all(&artifact_dir)?;
        let base_bookmark = spec["base_bookmark"].as_str().unwrap_or("main").to_string();
        // The server resolved the bookmark when it accepted the run. Using the name
        // again here would branch from wherever the bookmark has since moved, and the
        // diff would then blame the agent for commits it never wrote.
        let base_revision = spec["base_revision"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let mut base = if base_revision.is_empty() {
            base_bookmark.clone()
        } else {
            base_revision
        };
        let issue_id = spec["issue_id"].as_str().unwrap_or_default().to_string();
        let attempt = spec["attempt"].as_i64().unwrap_or(0);
        let model = spec["model"].as_str().unwrap_or_default().to_string();
        let system_prompt = spec["prompt"].as_str().unwrap_or_default().to_string();
        let input_path = PathBuf::from(spec["input_path"].as_str().unwrap_or_default());
        let wall_clock = spec["timeout_minutes"]
            .as_i64()
            .unwrap_or(hulahoop_core::AGENT_WALL_CLOCK_MINUTES);

        // What the checkout held before this turn; a task's first turn makes
        // the checkout, so all of it counts as the run's.
        let before = if checkout.exists() {
            dir_size(&checkout)
        } else {
            0
        };
        meter.watch_disk(&checkout, before);

        // Other tasks' runs share the mirror, and every jj command writes its
        // operation log, so changes to it take turns. The agent's own turn runs
        // without the lock; it only works in this task's checkout.
        let mirror_turn = mirror_lock(&repo_path);
        let turn = mirror_turn.lock().await;
        // The task's checkout is a workspace of the mirror, reused across its
        // turns; the checkout lock keeps every other turn out of it.
        // Everything after this point asks the checkout.
        let mirror = Vcs::detect(&repo_path)?;
        mirror.ensure_vcs()?;
        // A task that was in flight when its repository moved to a fresh mirror
        // can name a revision the mirror never had; its bookmark on the remote,
        // or the repository's base there, is where it picks up instead.
        let repo_base = spec["repo_base_bookmark"].as_str().unwrap_or_default();
        let start = mirror.resolve_first(&[
            base.clone(),
            base_bookmark.clone(),
            on_origin(&base_bookmark),
            on_origin(repo_base),
            repo_base.to_string(),
        ])?;
        if mirror.resolve(&base).ok().as_deref() != Some(start.as_str()) {
            tracing::warn!(run_id, %base, %start, "the start revision is not in the mirror; starting from its bookmark instead");
        }
        base = start;
        mirror.add_workspace(&checkout, &base)?;
        let vcs = Vcs::detect(&checkout)?;

        // A rework starts on the previous head; the task lands on the repository's
        // base. Moving the work onto the newest base before the turn keeps the pull
        // request mergeable and leaves conflicts to the agent that understands them.
        let carried = match spec["repo_base_bookmark"].as_str().filter(|b| !b.is_empty()) {
            Some(landing) => match vcs.newest_base(landing) {
                Some(newest) => vcs.carry_onto(&checkout, &base, &newest).unwrap_or_else(|error| {
                    tracing::warn!(%error, run_id, "could not move the work onto the newest base");
                    None
                }),
                None => None,
            },
            None => None,
        };
        // The scaffolding merge goes before the run is reported, however it
        // ends: the server starts the task's next turn the moment it hears.
        *scaffold = carried.as_ref().and_then(|c| c.merge.clone());
        drop(turn);
        if let Some(carried) = &carried {
            base = carried.diff_base.clone();
            self.client
                .event(
                    run_id,
                    "rebase",
                    json!({ "onto": spec["repo_base_bookmark"], "conflicts": carried.conflicts }),
                )
                .await
                .ok();
        }
        // After the carry: the working copy it builds starts from the base's tree,
        // which would drop a generated `.envrc` written before it.
        ensure_envrc(&checkout)?;

        self.client
            .event(
                run_id,
                "checkout",
                json!({ "path": checkout, "base": base, "bookmark": base_bookmark }),
            )
            .await
            .ok();

        // The run has a home of its own, gone with the run. It and the sandbox come
        // before the first command that runs the checkout's code, setup included.
        let home = run_home(&self.data_dir, run_id)?;
        let cache = repo_cache(&self.data_dir, spec);
        let confine = confinement(
            spec,
            &TurnPaths {
                workdir: &checkout,
                home: &home,
                artifact_dir: &artifact_dir,
                mirror: Some(&repo_path),
                cache: cache.as_deref(),
            },
            &self.data_dir,
        )?;
        let vcs = vcs.confined(confine.clone());
        let setup = self
            .run_setup(&checkout, &artifact_dir, watch, confine.as_ref())
            .await?;
        watch.go_on()?;
        if let Some(failure) = setup {
            if let Some(merge) = scaffold.take() {
                let _turn = mirror_turn.lock().await;
                let _ = mirror.abandon(&merge);
            }
            self.post_completion(
                run_id,
                meter.attach(json!({ "status": "failed", "error": failure })),
            )
            .await?;
            return Ok(());
        }

        // Its login files go however this function ends, after the hand-back has
        // read them.
        let login = LoginFiles::new(spec, &home);
        let env = agent_env(spec, &checkout, &self.data_dir, &home, confine.as_ref())?;
        let host_login = HostLogin::take(
            spec,
            &home,
            &login_cache(spec, &self.data_dir),
            host_home().as_deref(),
        );
        let run_tools = match self.prepare_tools(spec, adapter, &home).await? {
            Ok(run_tools) => run_tools,
            Err(error) => {
                // As for a failed setup: the scaffolding goes before the
                // server hears, since it starts the task's next turn at once.
                if let Some(merge) = scaffold.take() {
                    let _turn = mirror_turn.lock().await;
                    let _ = mirror.abandon(&merge);
                }
                return self.stop_without_tools(run_id, watch, &error).await;
            }
        };
        let redactor = Redactor::new(spec, &env);
        self.write_skills(spec, &checkout)?;
        write_memories(spec, &checkout)?;
        let agent_name = spec["agent_name"].as_str().unwrap_or_default();
        let mut message = adapter::message_for(agent_name, &input_path, &checkout);
        if let Some(conflicts) = carried
            .as_ref()
            .map(|c| &c.conflicts)
            .filter(|c| !c.is_empty())
        {
            message.push_str(&conflict_note(
                spec["repo_base_bookmark"].as_str().unwrap_or("main"),
                conflicts,
            ));
        }

        // Every adapter goes through the same spawn path, the fake one included:
        // a test that does not exercise the real plumbing proves nothing about it.
        let system_prompt = format!(
            "{system_prompt}{}",
            adapter::repo_instructions(adapter, &checkout)
        );
        let prompt_file = adapter::write_system_prompt(&artifact_dir, &system_prompt)?;
        let session = adapter::Session {
            id: run_id,
            home: &home,
            pass: adapter::Pass::First,
        };
        let invocation = adapter::invocation(
            adapter,
            &model,
            &prompt_file,
            &message,
            run_tools.as_ref(),
            run_tools.as_ref().map(|_| &session),
        )?;
        let (invocation, confine) = confine_invocation(invocation, confine)?;
        // The base is resolved once, before the agent starts: from here on the
        // live diff only reads the checkout with git, never with jj.
        let resolved = {
            let _turn = mirror_turn.lock().await;
            vcs.resolve(&base)
        };
        let live_diff = match resolved {
            Ok(commit) => {
                crate::live::LiveDiffSource::new(&checkout, &commit, confine.clone()).await
            }
            Err(error) => {
                tracing::debug!(run_id, %error, "could not resolve the live diff's base");
                None
            }
        };
        if live_diff.is_none() {
            tracing::info!(run_id, checkout = %checkout.display(), "git cannot read this checkout; no live diff for this run");
        }
        let started = Instant::now();
        let mut outcome = self
            .spawn_and_stream(
                run_id,
                &checkout,
                &artifact_dir,
                &invocation,
                &system_prompt,
                &message,
                &env,
                wall_clock,
                live_diff,
                &redactor,
                watch,
                confine.as_ref(),
            )
            .await;
        // The reminder pass needs the login files, so it comes before they go.
        if let (Ok(outcome), Some(tools)) = (outcome.as_mut(), run_tools.as_ref()) {
            let changed = may_remind(outcome, watch) && {
                let _turn = mirror_turn.lock().await;
                !vcs.changed_paths(&checkout, &base)
                    .unwrap_or_default()
                    .is_empty()
            };
            let pass = ReminderPass {
                adapter,
                model: &model,
                prompt_file: &prompt_file,
                tools,
                mcp_url: spec["mcp_url"].as_str().unwrap_or_default(),
                mcp_token: spec["mcp_token"].as_str().unwrap_or_default(),
                home: &home,
                first: &invocation,
                workdir: &checkout,
                artifact_dir: &artifact_dir,
                system_prompt: &system_prompt,
                env: &env,
                redactor: &redactor,
                confine: confine.as_ref(),
                wall_clock_minutes: wall_clock,
                started,
                changed,
            };
            self.remind_if_owed(run_id, watch, outcome, pass).await;
        }
        self.hand_back(&format!("runs/{run_id}"), spec, &home).await;
        if let Some(host_login) = &host_login {
            host_login.keep(&home);
        }
        drop(login);
        let mut outcome = outcome?;
        // A stopped run publishes nothing: the server has already ended it,
        // and the task may have moved on.
        watch.go_on()?;

        // The team is named in the workflow, so the commit carries the agent's
        // own name: `Test Author` becomes `hulahoop-dev-test-author`.
        let agent_name = spec["commit_agent_name"].as_str();
        let author_name = hulahoop_core::commit_name(spec["commit_app_slug"].as_str(), agent_name);
        let author_email = hulahoop_core::commit_email(
            spec["commit_app_id"].as_str(),
            spec["commit_app_slug"].as_str(),
            agent_name,
        );
        let turn = mirror_turn.lock().await;
        vcs.set_working_copy_author(&checkout, &author_name, &author_email)
            .with_context(|| {
                format!(
                    "the loop could not take ownership of the commit as {}; refusing to produce a commit under somebody else's name",
                    author_name
                )
            })?;
        // Did this turn change anything? A turn that read, answered and left the
        // checkout alone produced no commit, so it publishes no head: the next turn
        // in line still starts from the last head that carried a change.
        let touched = !vcs
            .changed_paths(&checkout, &base)
            .unwrap_or_default()
            .is_empty();
        // A head with conflicts cannot be pushed or merged, so a turn that leaves
        // any behind fails instead of publishing one.
        let unresolved = if touched {
            vcs.conflicted_paths(&checkout).unwrap_or_default()
        } else {
            Vec::new()
        };
        if !unresolved.is_empty() {
            outcome.error = Some(format!(
                "the turn left conflicts in {}, so its work was not published",
                unresolved.join(", ")
            ));
        }
        let changed = touched && unresolved.is_empty();
        // A commit with no message cannot be pushed and reads as noise in `jj log`.
        // The author says who; the subject the agent gave the turn says what it
        // changed, so every turn on a task reads differently in the log. A turn
        // that gave none falls back to the task's title.
        if changed {
            // The title the agent named with `name_commit`; nothing is read
            // from its closing message.
            let named = match self.client.turn_result(run_id).await {
                Ok(result) => result.commit_title.filter(|title| !title.trim().is_empty()),
                Err(error) => {
                    tracing::warn!(%error, run_id, "could not ask for the turn's commit title");
                    None
                }
            };
            let subject = named.unwrap_or_else(|| {
                spec["issue"]["title"]
                    .as_str()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or("Work on the task")
                    .to_string()
            });
            vcs.describe_as(&checkout, &subject, &author_name, &author_email)
                .with_context(|| "describing the commit")?;
        }
        drop(turn);
        // A head that fails `fmt-check` in CI is a head nobody can merge, so the
        // loop formats the tree before it records the diff.
        self.format_tree(&checkout, &artifact_dir, watch, confine.as_ref());
        watch.go_on()?;
        meter.disk_after(dir_size(&checkout));
        let turn = mirror_turn.lock().await;
        let (commit_name, commit_email) = vcs.working_copy_author(&checkout).unwrap_or_default();

        let diff = vcs.diff_from(&checkout, &base).unwrap_or_default();
        let changed_paths = vcs.changed_paths(&checkout, &base).unwrap_or_default();
        let commit = vcs.working_copy_revision(&checkout).unwrap_or_default();

        // The bookmark the server will resolve later. It is created here because
        // only the checkout knows the commit id.
        let published: Vec<String> = if changed {
            let name = format!("issue/{issue_id}/head/{attempt}");
            let _ = vcs.set_bookmark_here(&checkout, &name);
            vec![name]
        } else {
            Vec::new()
        };
        // A workspace shares the mirror's repository, so the bookmark set above is
        // already in the mirror; a pull request job pushes it from there.
        let _ = &published;

        // The checkout stays: the task's next turn reuses it, build outputs and
        // all, and it goes when the task is merged, closed or cancelled.
        // Scaffolding and empty commits are litter in everybody's `jj log`: the
        // merge only measured the diff, and a turn that changed nothing published
        // nothing, so its working copy has no reason to outlive it. The next turn
        // brings the stale checkout back with `jj workspace update-stale`. A turn
        // that left conflicts published nothing either, but its work stays in its
        // commit for a person to look at. Both go before the run is reported:
        // the server starts the task's next turn the moment it hears, and that
        // turn must find the mirror as this one leaves it.
        if !touched && !commit.is_empty() {
            let _ = mirror.abandon(&commit);
        }
        if let Some(merge) = scaffold.take() {
            let _ = mirror.abandon(&merge);
        }
        drop(turn);

        let status = run_status(&outcome);

        let artifact_limit_hit = dir_size(&artifact_dir) > hulahoop_core::ARTIFACT_LIMIT_BYTES;

        self.post_completion(
            run_id,
            meter.attach(json!({
                "status": status,
                "exit_code": outcome.exit_code,
                "error": outcome.error,
                "diff": diff,
                "changed_paths": changed_paths,
                "commit": if changed { Some(commit.clone()) } else { None },
                "body": outcome.final_text,
                "reminded": outcome.reminded,
                "plan": read_plan(&artifact_dir),
                "artifact_limit_hit": artifact_limit_hit,
                "commit_name": commit_name,
                "commit_email": commit_email,
                "transcript": transcript_tail(&outcome),
                "sandbox": sandbox_report(confine.as_ref()),
            })),
        )
        .await?;
        Ok(())
    }

    async fn run_job(&self, envelope: Value) -> Result<()> {
        let job = &envelope["job"];
        let spec = &envelope["spec"];
        let job_id = job["id"].as_str().context("job has no id")?.to_string();
        let kind = spec["kind"].as_str().unwrap_or_default().to_string();

        // A cleanup and a forgotten mirror only delete; cloning or fetching the
        // mirror first would be work for nothing. Every other job works from an
        // up-to-date mirror, and one that cannot have it fails with the reason.
        let result = match kind.as_str() {
            "cleanup" => {
                // A run still finishing in the checkout (one the server has
                // just cancelled) keeps it until it is done. Forgetting the
                // workspace is an operation in the mirror, which a live run of
                // another task may be changing too.
                let mirror = spec["repo_path"].as_str().unwrap_or_default().trim();
                match owned_checkout(
                    &self.data_dir,
                    &spec["payload"]["project_id"],
                    &spec["payload"]["issue_id"],
                ) {
                    Ok(checkout) => {
                        let in_use = checkout_lock(&checkout);
                        let _in_checkout = in_use.lock().await;
                        let lock = mirror_lock(Path::new(mirror));
                        let _turn = lock.lock().await;
                        job_cleanup(&self.data_dir, spec)
                    }
                    Err(error) => Err(error),
                }
            }
            "forget_mirror" => job_forget_mirror(&self.data_dir, spec).await,
            _ => match host_repository(spec).await {
                Ok(repo_path) => match kind.as_str() {
                    "fetch" => {
                        let lock = mirror_lock(&repo_path);
                        let _turn = lock.lock().await;
                        self.job_fetch(&repo_path, spec).await
                    }
                    "land" => {
                        // Landing moves a bookmark in the mirror, which a fetch
                        // in the other lane or a live run must not interleave with.
                        let lock = mirror_lock(&repo_path);
                        let _turn = lock.lock().await;
                        job_land(&repo_path, spec)
                    }
                    "preflight" => self.job_preflight(&repo_path, spec, &job_id).await,
                    "bookmark" => {
                        let lock = mirror_lock(&repo_path);
                        let _turn = lock.lock().await;
                        self.job_bookmark(&repo_path, spec).await
                    }
                    "open_pr" => self.job_open_pr(&repo_path, spec).await,
                    "review_pr" => job_review_pr(spec).await,
                    "watch_checks" => job_watch_checks(spec).await,
                    "lumi" => self.job_lumi(&repo_path, spec, &job_id).await,
                    other => Err(anyhow!("unknown job kind {other}")),
                },
                Err(error) => Err(error),
            },
        };

        if kind == "lumi" {
            if let Ok(id) = uuid::Uuid::parse_str(&job_id) {
                let _ =
                    std::fs::remove_dir_all(self.data_dir.join("home/lumi").join(id.to_string()));
            }
        }
        match result {
            Ok(value) => self.client.complete_job(&job_id, value, None).await?,
            Err(error) => {
                self.client
                    .complete_job(&job_id, Value::Null, Some(error.to_string()))
                    .await?
            }
        }
        Ok(())
    }

    async fn job_fetch(&self, repo_path: &Path, span: &Value) -> Result<Value> {
        let vcs = Vcs::detect(repo_path)?;
        vcs.ensure_vcs()?;
        vcs.fetch()?;
        let base_bookmark = span["base_bookmark"].as_str().unwrap_or("main");
        // After a fetch the remote bookmark is the truth; fall back to the local
        // one when the repo has no remote.
        let remote = format!("{base_bookmark}@origin");
        let revision = vcs
            .base_revision(&remote)?
            .or(vcs.base_revision(base_bookmark)?)
            .unwrap_or_default();
        if revision.is_empty() {
            return Err(anyhow!(
                "bookmark {base_bookmark} does not exist in the repo; set it in the repo, then fetch again"
            ));
        }
        // The recorded base can be ahead of what the remote says: a landing was
        // recorded after the remote answered an earlier fetch, or the remote
        // lags. Reporting that, and which base it was compared with, lets the
        // server keep the newer base instead of moving it back.
        let recorded = span["base_revision"].as_str().unwrap_or_default().trim();
        let behind = !recorded.is_empty()
            && recorded != revision
            && vcs.is_strict_ancestor(&revision, recorded).unwrap_or(false);
        self.keep_reference(&vcs, span, &revision);
        let readme_line = README_NAMES
            .iter()
            .filter_map(|name| vcs.file_at(&revision, name).ok())
            .find(|text| !text.trim().is_empty())
            .and_then(|text| contract::readme_summary(&text));
        Ok(json!({
            "base_revision": revision,
            "behind": behind,
            "compared_with": recorded,
            "readme_line": readme_line,
        }))
    }

    /// Refreshes the fetched repository's reference copy when its project
    /// keeps one, and removes it when it no longer does. Neither fails a fetch.
    fn keep_reference(&self, vcs: &Vcs, span: &Value, revision: &str) {
        let Some(id) = span["repo_id"]
            .as_str()
            .and_then(|raw| uuid::Uuid::parse_str(raw).ok())
        else {
            return;
        };
        let dir = contract::reference_dir(&self.data_dir, &id);
        let kept = if span["reference"].as_bool() == Some(true) {
            vcs.refresh_reference(&dir, revision)
        } else if dir.exists() {
            vcs.remove_reference(&dir)
        } else {
            Ok(())
        };
        if let Err(error) = kept {
            tracing::warn!(dir = %dir.display(), "reference copy not kept: {error:#}");
        }
    }

    async fn job_preflight(&self, repo_path: &Path, span: &Value, job_id: &str) -> Result<Value> {
        let payload = &span["payload"];
        let adapter = Adapter::parse(payload["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter"))?;
        let model = payload["model"].as_str().unwrap_or_default().to_string();

        // The probe runs where the agent will run: inside the repo's dev shell,
        // because a CLI that only exists on the host PATH proves nothing. direnv
        // refuses an unauthorised `.envrc`, and the user's own tree is the one
        // place the runner may not approve silently, so approval is per repo and
        // idempotent.
        let has_envrc = repo_path.join(".envrc").exists();
        let direnv_home = self.data_dir.join("direnv");
        if has_envrc {
            // `direnv allow` has to write into the same XDG home the probe will
            // read, so both get the same environment.
            std::fs::create_dir_all(&direnv_home).ok();
            let _ = Command::new("direnv")
                .arg("allow")
                .arg(repo_path)
                .env("XDG_DATA_HOME", &direnv_home)
                .env("NO_COLOR", "1")
                .output();
        }
        let command = contract::probe_command(adapter, &model);
        let argv: Vec<String> = if has_envrc {
            command
        } else {
            // Without a dev shell the probe still tells us whether the CLI exists.
            vec![
                command.last().cloned().unwrap_or_default(),
                "--version".into(),
            ]
        };
        // The probe needs a home and a PATH the dev shell agrees with, and
        // nothing else from the runner. The home is its own, so seeding it
        // never clears the home of a run that is going.
        let id = uuid::Uuid::parse_str(job_id).context("invalid preflight job id")?;
        let home = self.data_dir.join("home/preflight").join(id.to_string());
        std::fs::create_dir_all(&home)?;
        seed_home(&home);
        let path = if adapter == Adapter::Fake {
            std::env::var("PATH").unwrap_or_default()
        } else {
            dev_shell_path(repo_path, None)
                .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
        };
        let mut env: Vec<(String, String)> = vec![
            ("PATH".into(), path.clone()),
            ("HOME".into(), home.to_string_lossy().to_string()),
            (
                "XDG_DATA_HOME".into(),
                direnv_home.to_string_lossy().to_string(),
            ),
            ("NO_COLOR".into(), "1".into()),
        ];
        // The probe runs the repository's CLI: it may read the repository and
        // write only its own home. Inside the sandbox the dev shell has already
        // been asked, so the CLI runs on the PATH it gave.
        let output = match job_confinement(span, &self.data_dir, &home, &home, &path) {
            Ok(Some(mut confine)) => {
                confine.read_also(repo_path);
                confine.apply(&mut env);
                let direct = argv.strip_prefix(&["direnv".into(), "exec".into(), ".".into()]);
                let direct = direct.unwrap_or(&argv);
                let tool: Vec<&str> = direct.iter().map(String::as_str).collect();
                confine
                    .command(repo_path, tool[0], &tool[1..])
                    .and_then(|mut command| Ok(command.env_clear().envs(env).output()?))
            }
            Ok(None) => Command::new(&argv[0])
                .args(&argv[1..])
                .current_dir(repo_path)
                .env_clear()
                .envs(env)
                .output()
                .map_err(anyhow::Error::from),
            Err(error) => Err(error),
        };
        let _ = std::fs::remove_dir_all(&home);

        let (ok, detail) = match output {
            Ok(output) => {
                let text = if output.status.success() {
                    String::from_utf8_lossy(&output.stdout).trim().to_string()
                } else {
                    String::from_utf8_lossy(&output.stderr).trim().to_string()
                };
                let detail = if text.is_empty() {
                    format!("exit {}", output.status)
                } else {
                    text.lines().last().unwrap_or_default().to_string()
                };
                (output.status.success(), detail)
            }
            Err(error) => (false, error.to_string()),
        };

        Ok(json!({
            "agent_id": payload["agent_id"].as_str().unwrap_or_default(),
            "ok": ok,
            "detail": detail,
        }))
    }

    /// One Lumi answer: the workspace's harness, run once with the question and
    /// the snapshot the server packed. The process works from an empty scratch
    /// directory — Lumi reads a snapshot and writes a reply, never the repo —
    /// while the repo's dev shell supplies the PATH the CLI lives on.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn job_lumi(&self, repo_path: &Path, spec: &Value, job_id: &str) -> Result<Value> {
        let payload = &spec["payload"];
        let adapter = Adapter::parse(payload["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter"))?;
        let model = payload["model"].as_str().unwrap_or_default();
        let system_prompt = payload["system_prompt"].as_str().unwrap_or_default();
        let mut message = payload["message"].as_str().unwrap_or_default().to_string();
        if let Some(history) = payload["history"].as_array().filter(|h| !h.is_empty()) {
            let lines: Vec<String> = history
                .iter()
                .map(|turn| {
                    format!(
                        "{}: {}",
                        turn["role"].as_str().unwrap_or("user"),
                        turn["text"].as_str().unwrap_or_default()
                    )
                })
                .collect();
            message = format!(
                "Earlier in this conversation:\n\n{}\n\n---\n\n{message}",
                lines.join("\n\n")
            );
        }

        let workdir = PathBuf::from(spec["artifact_dir"].as_str().unwrap_or_default());
        std::fs::create_dir_all(&workdir)?;

        let has_envrc = repo_path.join(".envrc").exists();
        let direnv_home = self.data_dir.join("direnv");
        if has_envrc {
            std::fs::create_dir_all(&direnv_home).ok();
            let _ = Command::new("direnv")
                .arg("allow")
                .arg(repo_path)
                .env("XDG_DATA_HOME", &direnv_home)
                .env("NO_COLOR", "1")
                .output();
        }
        // Each question has a private home: concurrent runners and credential
        // changes cannot replace another question's live login files.
        let id = uuid::Uuid::parse_str(job_id).context("invalid Lumi job id")?;
        let home = self.data_dir.join("home/lumi").join(id.to_string());
        std::fs::create_dir_all(&home)?;
        seed_home(&home);
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        // The repository's own dev shell is asked from outside the sandbox: its
        // `.envrc` is the merged one, in the mirror an agent cannot write.
        let path = if adapter == Adapter::Fake {
            std::env::var("PATH").unwrap_or_default()
        } else {
            dev_shell_path(repo_path, None)
                .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
        };
        let mut env: Vec<(String, String)> = vec![
            ("PATH".into(), path),
            ("HOME".into(), home.to_string_lossy().to_string()),
            (
                "TMPDIR".into(),
                std::env::temp_dir().to_string_lossy().to_string(),
            ),
            ("NO_COLOR".into(), "1".into()),
            (
                "XDG_DATA_HOME".into(),
                direnv_home.to_string_lossy().to_string(),
            ),
        ];

        let login = LoginFiles::new(spec, &home);
        apply_credential(&mut env, spec, &home)?;
        let redactor = Redactor::new(spec, &env);
        let prompt_file = adapter::write_system_prompt(&home, system_prompt)?;
        let invocation = adapter::invocation(adapter, model, &prompt_file, &message, None, None)?;
        // Lumi reads a snapshot and writes a reply: its question's directory and
        // its own home are all it may write.
        let raw_path = env
            .iter()
            .find(|(key, _)| key == "PATH")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        let confine = job_confinement(spec, &self.data_dir, &workdir, &home, &raw_path)?;
        let (invocation, confine) = confine_invocation(invocation, confine)?;
        if let Some(confine) = &confine {
            confine.apply(&mut env);
        }
        let mut child = adapter::spawn(&invocation, &workdir, &env, confine.as_ref())?;
        let pid = child.id() as i64;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("the harness has no stdout"))?;
        // The harness writes auth and model errors to stderr. Drain it while
        // stdout streams to prevent a full pipe from blocking the process.
        // Keep only a bounded in-memory sample for a safe category on failure.
        let stderr = child.stderr.take().context("the harness has no stderr")?;
        let stderr_task = std::thread::spawn(move || {
            let mut sample = String::new();
            let mut reader = BufReader::new(stderr);
            let mut chunk = [0u8; 4096];
            loop {
                use std::io::Read;
                let Ok(size) = reader.read(&mut chunk) else {
                    break;
                };
                if size == 0 {
                    break;
                }
                if sample.len() < 16_384 {
                    let remaining = 16_384 - sample.len();
                    sample.push_str(&String::from_utf8_lossy(&chunk[..size.min(remaining)]));
                }
            }
            sample
        });
        let (line_tx, mut line_rx) = mpsc::unbounded_channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = line_tx.send(line);
            }
        });

        let mut transcript = Transcript {
            forbidden: vec![system_prompt.to_string(), message.clone()],
            ..Default::default()
        };
        let wall_clock = Duration::from_secs((hulahoop_core::LUMI_WALL_CLOCK_MINUTES as u64) * 60);
        let started = Instant::now();
        let mut timed_out = false;
        loop {
            let left = wall_clock.saturating_sub(started.elapsed());
            if left.is_zero() {
                timed_out = true;
                kill_group(pid);
                break;
            }
            tokio::select! {
                line = line_rx.recv() => {
                    match line {
                        Some(line) => transcript.feed(&redactor.redact(&line)),
                        None => break,
                    }
                }
                _ = tokio::time::sleep(left) => {
                    timed_out = true;
                    kill_group(pid);
                    break;
                }
            }
        }
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => tokio::time::sleep(Duration::from_millis(100)).await,
                Err(error) => break Err(error),
            }
        };
        self.hand_back(&format!("jobs/{job_id}"), spec, &home).await;
        drop(login);
        let status = status?;
        if timed_out {
            bail!(
                "the harness did not answer within {} minutes",
                hulahoop_core::LUMI_WALL_CLOCK_MINUTES
            );
        }
        let stderr = stderr_task.join().unwrap_or_default();
        if !status.success() {
            let category = lumi_failure_category(&stderr, &transcript.haystack());
            bail!("the harness exited with {:?}: {category}", status.code());
        }

        let text = transcript.final_text();
        if text.trim().is_empty() {
            bail!("the harness answered with nothing");
        }
        Ok(parse_lumi_reply(&text))
    }

    async fn job_open_pr(&self, repo_path: &Path, spec: &Value) -> Result<Value> {
        let pull = &spec["pull_request"];
        let run_id = pull["run_id"]
            .as_str()
            .context("a pull request job needs the run it is for")?
            .to_string();
        let remote = spec["remote_url"]
            .as_str()
            .context("this repository has no origin remote, so there is nothing to open a pull request against")?;
        let (owner, name) = github_remote(remote)?;
        let jwt = pull["app_token"].as_str().context(
            "no GitHub app is stored, or its key cannot sign, so the loop cannot push as itself",
        )?;
        let head = pull["head_revision"]
            .as_str()
            .context("the run has no head revision to push")?;
        let branch = pull["branch"]
            .as_str()
            .context("the pull request job has no branch name")?
            .to_string();
        let base = spec["base_bookmark"].as_str().unwrap_or("main");

        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        let installation = installation_token(&http, jwt, &owner, &name).await?;
        // A rework rewrites the head, so the branch is force-updated rather than
        // rejected; the pull request itself is the same one.
        let existing = pull["number"].as_i64();
        // The push reads the mirror while live runs of other tasks change it.
        let lock = mirror_lock(repo_path);
        let turn = lock.lock().await;
        push_commit(
            repo_path,
            &installation,
            &owner,
            &name,
            head,
            &branch,
            existing.is_some(),
        )?;
        drop(turn);

        // The description says what was asked; the run's own summary says what
        // was done, which is what a reader of the pull request wants first.
        let summary = pull["summary"].as_str().unwrap_or("").trim();
        let summary = if summary.is_empty() {
            "The agent left no summary for this change."
        } else {
            summary
        };
        let review = pull["review"].as_str().unwrap_or("").trim();
        let mut body = format!(
            "{}\n\n---\n\n**What changed**\n\n{summary}\n",
            pull["body"].as_str().unwrap_or("")
        );
        if !review.is_empty() {
            body.push_str(&format!("\n**Reviewer verdict**\n\n{review}\n"));
        }
        body.push_str("\n_Opened by Hulahoop._\n");
        let title = pull["title"]
            .as_str()
            .map(|title| format!("{title} (hulahoop)"))
            .unwrap_or_else(|| format!("hulahoop: {branch}"));
        if let Some(number) = existing {
            // The same pull request, with the new head and the story so far.
            update_pull_request(&http, &installation, &owner, &name, number, &title, &body).await?;
            return Ok(json!({
                "run_id": run_id,
                "pr_url": format!("https://github.com/{owner}/{name}/pull/{number}"),
                "pr_number": number,
                "pr_branch": branch,
            }));
        }
        let (pr_url, pr_number) = open_pull_request(
            &http,
            PullRequest {
                token: &installation,
                owner: &owner,
                repo: &name,
                branch: &branch,
                base,
                title: &title,
                body: &body,
            },
        )
        .await?;

        Ok(json!({
            "run_id": run_id,
            "pr_url": pr_url,
            "pr_number": pr_number,
            "pr_branch": branch,
        }))
    }

    async fn job_bookmark(&self, repo_path: &Path, span: &Value) -> Result<Value> {
        let payload = &span["payload"];
        let name = payload["name"]
            .as_str()
            .context("bookmark job needs a name")?;
        let revision = payload["from"].as_str().unwrap_or("main");
        let vcs = Vcs::detect(repo_path)?;
        let resolved = vcs.set_bookmark(name, revision)?;
        Ok(json!({ "revision": resolved }))
    }

    /// Write the agent's skills into the checkout, where the harness can open the
    /// one its description calls for.
    ///
    /// They live under `.hulahoop/`, which every repository the loop works in
    /// ignores: a file the agent was given to read is not part of the change it is
    /// making, so it must not show up in the diff, in the commit, or in a review.
    fn write_skills(&self, spec: &Value, checkout: &Path) -> Result<()> {
        write_skills(spec, checkout)
    }

    /// `just setup` is the only recipe allowed to need the network, and it is
    /// idempotent, so a failure here is a repo problem, not a flake.
    async fn run_setup(
        &self,
        checkout: &Path,
        artifact_dir: &Path,
        watch: &RunWatch,
        confine: Option<&Confinement>,
    ) -> Result<Option<String>> {
        let log = artifact_dir.join("setup.log");
        let outcome = run_command(
            checkout,
            &["direnv", "exec", ".", "just", "setup"],
            hulahoop_core::SETUP_WALL_CLOCK_MINUTES,
            Some(&log),
            Some(watch),
            confine,
        )?;
        if outcome.timed_out {
            return Ok(Some(format!(
                "`just setup` did not finish within {} minutes",
                hulahoop_core::SETUP_WALL_CLOCK_MINUTES
            )));
        }
        if outcome.exit_code != Some(0) {
            let tail = std::fs::read_to_string(&log).unwrap_or_default();
            let tail: String = tail.lines().rev().take(20).collect::<Vec<_>>().join("\n");
            return Ok(Some(format!(
                "`just setup` failed (exit {:?}). Hulahoop runs it in a clean shell, so this is usually a missing toolchain or a certificate problem.\n{}",
                outcome.exit_code, tail
            )));
        }
        Ok(None)
    }

    fn format_tree(
        &self,
        checkout: &Path,
        artifact_dir: &Path,
        watch: &RunWatch,
        confine: Option<&Confinement>,
    ) {
        if std::fs::create_dir_all(artifact_dir).is_err() {
            return;
        }
        let summary = match run_command(
            checkout,
            &["direnv", "exec", ".", "just", "--summary"],
            hulahoop_core::SETUP_WALL_CLOCK_MINUTES,
            None,
            Some(watch),
            confine,
        ) {
            Ok(outcome) => outcome.final_text,
            Err(_) => return,
        };
        if !summary.split_whitespace().any(|recipe| recipe == "fmt") {
            return;
        }
        let log = artifact_dir.join("just-fmt.log");
        let _ = run_command(
            checkout,
            &["direnv", "exec", ".", "just", "fmt"],
            hulahoop_core::SETUP_WALL_CLOCK_MINUTES,
            Some(&log),
            Some(watch),
            confine,
        );
    }

    /// One heartbeat for the agent `pid`; a reply that says the server has
    /// stopped the run stops it here too.
    async fn beat(&self, run_id: &str, pid: i64, watch: &RunWatch) {
        if let Ok(Some(status)) = self.client.heartbeat(run_id, Some(pid), Some(pid)).await {
            if run_is_over(&status) {
                tracing::info!(run_id, %status, "the server stopped the run");
                watch.stop();
            }
        }
    }

    /// Hand back a login the harness refreshed, before the home it is in
    /// goes. Best effort: a failed hand-back costs a sign-in later,
    /// never this run. The login itself is never logged.
    async fn hand_back(&self, owner: &str, spec: &Value, home: &Path) {
        let Some((refresh, entry)) = refreshed_login(spec, home) else {
            return;
        };
        let body = json!({ "connector": refresh.connector, "row": refresh.row, "entry": entry });
        match self.client.hand_back_credential(owner, body).await {
            Ok(()) => {
                tracing::info!(owner, connector = %refresh.connector, "handed back a refreshed login")
            }
            Err(error) => tracing::warn!(owner, %error, "could not hand back a refreshed login"),
        }
    }

    /// The recipes a repository declares beyond the suite, run at the same revision
    /// the suite ran at. The pull request's checks run `just ci`, so a head that
    /// passes the suite and fails `fmt-check` is a head that was never finished.
    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn spawn_and_stream(
        &self,
        run_id: &str,
        checkout: &Path,
        artifact_dir: &Path,
        invocation: &adapter::Invocation,
        system_prompt: &str,
        message: &str,
        env: &[(String, String)],
        wall_clock_minutes: i64,
        live_diff: Option<crate::live::LiveDiffSource>,
        redactor: &Redactor,
        watch: &RunWatch,
        confine: Option<&Confinement>,
    ) -> Result<Outcome> {
        let meter = &watch.meter;
        let pid_slot = Arc::new(AtomicI64::new(0));
        let pgid_slot = Arc::new(AtomicI64::new(0));
        let (line_tx, mut line_rx) = mpsc::unbounded_channel::<(String, String)>();

        // The transcript shows the task message from here, whichever harness
        // runs: not every one echoes it. Best-effort, like the stdout lines.
        let _ = self
            .client
            .event(
                run_id,
                "prompt",
                json!({ "text": redactor.redact(message) }),
            )
            .await;

        let mut child = adapter::spawn(invocation, checkout, env, confine)?;
        let pid = child.id() as i64;
        pid_slot.store(pid, Ordering::SeqCst);
        pgid_slot.store(pid, Ordering::SeqCst);
        tracing::info!(run_id, pid, program = %invocation.program, "agent started");

        // The agent leads its own process group, and everything it starts is in
        // it: sampling the group on every heartbeat is what the run used. The
        // group is killed if the server stops the run.
        watch.enter(pid);
        meter.agent_is(pid);
        meter.sample(pid);
        self.beat(run_id, pid, watch).await;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("agent has no stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow!("agent has no stderr"))?;

        // stdout carries JSONL events; stderr carries the agent's own noise.
        let tx_stdout = line_tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx_stdout.send(("stdout".into(), line));
            }
        });
        let tx_stderr = line_tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx_stderr.send(("stderr".into(), line));
            }
        });
        drop(line_tx);

        let wall_clock = Duration::from_secs((wall_clock_minutes as u64).saturating_mul(60));
        let started = Instant::now();
        let mut transcript = Transcript {
            forbidden: vec![system_prompt.to_string(), message.to_string()],
            ..Default::default()
        };
        let mut outcome = Outcome::default();

        let heartbeat_every = Duration::from_secs(hulahoop_core::HEARTBEAT_INTERVAL_SECS as u64);
        let mut next_heartbeat = Instant::now() + heartbeat_every;
        // The transcript is an artifact the review screen reads, so it is written
        // where the server expects it while the run is still going.
        // A reminder pass adds to the first pass's transcript.
        let agent_log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(artifact_dir.join("agent.jsonl"))
            .ok()
            .map(|file| std::sync::Arc::new(std::sync::Mutex::new(std::io::BufWriter::new(file))));
        let mut log_bytes = 0usize;
        let mut artifact_limit_hit = false;

        // The working diff is taken every few seconds while the agent works, so
        // a person can watch the change grow. It runs beside this loop, so the
        // heartbeat and the output never wait on it; dropping it stops it.
        let _live_diff = live_diff.map(|source| {
            crate::live::spawn(
                self.client.clone(),
                run_id.to_string(),
                source,
                Duration::from_secs(hulahoop_core::LIVE_DIFF_INTERVAL_SECS),
                Duration::from_secs(hulahoop_core::LIVE_DIFF_TIMEOUT_SECS),
            )
        });

        loop {
            let wait = next_heartbeat.saturating_duration_since(Instant::now());
            tokio::select! {
                message = line_rx.recv() => {
                    match message {
                        Some((stream, line)) => {
                            log_bytes += line.len();
                            // Nothing the agent printed leaves the runner with
                            // the run's own keys or tokens in it.
                            let line = redactor.redact(&line);
                            if stream == "stdout" {
                                if let Some(log) = &agent_log {
                                    use std::io::Write;
                                    if let Ok(mut handle) = log.lock() {
                                        let _ = writeln!(handle, "{line}");
                                        let _ = handle.flush();
                                    }
                                }
                            }
                            if stream == "stdout" {
                                transcript.feed(&line);
                            }
                            outcome.lines.push(line.clone());
                            let _ = self
                                .client
                                .event(run_id, if stream == "stdout" { "stdout" } else { "stderr" }, json!({ "line": line }))
                                .await;
                        }
                        None => break,
                    }
                }
                _ = tokio::time::sleep(wait) => {
                    meter.sample(pid);
                    self.beat(run_id, pid, watch).await;
                    next_heartbeat = Instant::now() + heartbeat_every;
                }
            }
            if started.elapsed() > wall_clock {
                outcome.timed_out = true;
                kill_run(pid, meter);
                break;
            }
            if watch.is_out_of_memory() {
                kill_run(pid, meter);
                outcome.error = Some(HOST_OUT_OF_MEMORY.to_string());
                break;
            }
            if watch.is_out_of_disk() {
                kill_run(pid, meter);
                outcome.error = Some(DISK_NEARLY_FULL.to_string());
                break;
            }
            if log_bytes as u64 > hulahoop_core::ARTIFACT_LIMIT_BYTES {
                artifact_limit_hit = true;
                kill_run(pid, meter);
                outcome.error = Some(format!(
                    "the run wrote more than {} MB of output and was stopped",
                    hulahoop_core::ARTIFACT_LIMIT_BYTES / (1024 * 1024)
                ));
                break;
            }
        }

        if outcome.timed_out {
            outcome.error = Some(format!(
                "the agent did not finish within {wall_clock_minutes} minutes and was stopped"
            ));
        }

        // One last sample before the agent is reaped: until then it is still in
        // the table, with the CPU time of every child it reaped itself.
        meter.sample(pid);
        // Drain whatever the process wrote between the last read and its exit.
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => tokio::time::sleep(Duration::from_millis(100)).await,
                Err(error) => {
                    watch.leave();
                    return Err(error.into());
                }
            }
        };
        // The agent's group is gone, and its number free for the system to
        // hand out again: neither this runner nor a cancel on the server may
        // signal it from now on.
        watch.leave();
        let _ = self.client.heartbeat(run_id, Some(0), Some(0)).await;
        outcome.exit_code = status.and_then(|s| s.code()).map(i64::from);
        if outcome.exit_code != Some(0) && outcome.error.is_none() && !outcome.timed_out {
            let tail: Vec<&str> = outcome
                .lines
                .iter()
                .rev()
                .take(15)
                .map(String::as_str)
                .collect();
            outcome.error = Some(format!(
                "the agent exited with {:?}.\n{}",
                outcome.exit_code,
                tail.into_iter().rev().collect::<Vec<_>>().join("\n")
            ));
        }
        // The body is the handover, shown to people. Nothing is read out of
        // it: the turn's result comes from its tool calls.
        outcome.final_text = transcript.final_text();
        if artifact_limit_hit {
            // Complete_run rejects an over-limit artifact dir on its own, but the
            // runner is the one that saw the size grow.
            outcome.error = outcome.error.or(Some("artifact limit reached".into()));
        }
        Ok(outcome)
    }

    /// Asks a turn once more, in the same harness session, for the tool call
    /// it owed: a verdict or a question always, and a commit title when it
    /// changed files. Nothing is read from its closing message instead.
    ///
    /// Only a turn with tools that ended cleanly is asked. Tools that no
    /// longer answer fail the run as a failure of the host. The reminder
    /// pass itself never fails the run: whatever is still missing, the
    /// server decides what that means.
    async fn remind_if_owed(
        &self,
        run_id: &str,
        watch: &RunWatch,
        outcome: &mut Outcome,
        pass: ReminderPass<'_>,
    ) {
        if !may_remind(outcome, watch) {
            return;
        }
        let recorded = match self.client.turn_result(run_id).await {
            Ok(recorded) => recorded,
            Err(error) => {
                tracing::warn!(%error, run_id, "could not ask what the turn recorded; not reminding it");
                return;
            }
        };
        let given = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.trim().is_empty());
        let owes_result = !given(&recorded.verdict) && !given(&recorded.question);
        let owes_title = pass.changed && !given(&recorded.commit_title);
        if !owes_result && !owes_title {
            return;
        }
        if let Err(reason) = tools::check(self.client.http(), pass.mcp_url, pass.mcp_token).await {
            outcome.error = Some(tools::unreachable_error(&reason));
            return;
        }
        let message = adapter::reminder_message(owes_result, owes_title);
        let session = adapter::Session {
            id: run_id,
            home: pass.home,
            pass: adapter::Pass::Reminder,
        };
        let invocation = match adapter::invocation(
            pass.adapter,
            pass.model,
            pass.prompt_file,
            &message,
            Some(pass.tools),
            Some(&session),
        ) {
            // The first pass already found the program inside the sandbox.
            Ok(invocation) => adapter::Invocation {
                program: pass.first.program.clone(),
                ..invocation
            },
            Err(error) => {
                tracing::warn!(%error, run_id, "could not build the reminder");
                return;
            }
        };
        let used = (pass.started.elapsed().as_secs() / 60) as i64;
        let minutes =
            hulahoop_core::TOOL_REMINDER_MINUTES.min((pass.wall_clock_minutes - used).max(1));
        outcome.reminded = true;
        let reminder = self
            .spawn_and_stream(
                run_id,
                pass.workdir,
                pass.artifact_dir,
                &invocation,
                pass.system_prompt,
                &message,
                pass.env,
                minutes,
                None,
                pass.redactor,
                watch,
                pass.confine,
            )
            .await;
        match reminder {
            Ok(reminder) => {
                if reminder.exit_code != Some(0) || reminder.error.is_some() {
                    tracing::warn!(run_id, error = ?reminder.error, "the reminder pass did not end cleanly");
                }
                outcome.lines.extend(reminder.lines);
                if outcome.final_text.trim().is_empty() {
                    outcome.final_text = reminder.final_text;
                }
            }
            Err(error) => tracing::warn!(%error, run_id, "the reminder pass could not run"),
        }
    }
}

/// What a reminder pass needs to start the harness again, in the same
/// session and the same place as the first pass.
struct ReminderPass<'a> {
    adapter: Adapter,
    model: &'a str,
    prompt_file: &'a Path,
    tools: &'a RunTools,
    /// Where the tools answer, and the run's token for them.
    mcp_url: &'a str,
    mcp_token: &'a str,
    home: &'a Path,
    /// The first pass's invocation, whose program is already resolved.
    first: &'a adapter::Invocation,
    workdir: &'a Path,
    artifact_dir: &'a Path,
    system_prompt: &'a str,
    env: &'a [(String, String)],
    redactor: &'a Redactor,
    confine: Option<&'a Confinement>,
    wall_clock_minutes: i64,
    /// When the first pass started, so the reminder stays inside the turn's
    /// wall clock.
    started: Instant,
    /// Whether the turn changed files, so it owes a commit title.
    changed: bool,
}

/// Whether a turn ended cleanly enough to be asked for a call it owed.
fn may_remind(outcome: &Outcome, watch: &RunWatch) -> bool {
    outcome.exit_code == Some(0)
        && !outcome.timed_out
        && outcome.error.is_none()
        && !watch.is_stopped()
}

/// The sandbox of one turn, or `None` when the server turned it off, which is
/// said in the log on every run. A missing or unusable tool is an error, so a
/// run never quietly goes without the sandbox it was promised. The checkout's
/// `.envrc` is allowed from outside, and the dev shell is asked from inside.
fn confinement(spec: &Value, paths: &TurnPaths, data_dir: &Path) -> Result<Option<Confinement>> {
    let Some(mut confine) = confinement_without_dev_shell(spec, paths, data_dir)? else {
        return Ok(None);
    };
    allow_envrc(paths.workdir, Some(&confine));
    if let Some(dev_shell) = dev_shell_path(paths.workdir, Some(&confine)) {
        confine.use_dev_shell_path(&dev_shell);
    }
    Ok(Some(confine))
}

fn confinement_without_dev_shell(
    spec: &Value,
    paths: &TurnPaths,
    data_dir: &Path,
) -> Result<Option<Confinement>> {
    if Mode::from_spec(spec) == Mode::Off {
        tracing::warn!(
            run_id = spec["run_id"].as_str().unwrap_or_default(),
            "the agent sandbox is off for this run"
        );
        return Ok(None);
    }
    sandbox::check_available()?;
    let mut profile = sandbox::Profile::for_paths(paths, data_dir)?;
    let handed: Vec<PathBuf> = spec["reference_files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|path| path.as_str().map(PathBuf::from))
        .collect();
    profile.with_reference_files(&handed);
    let references: Vec<PathBuf> = spec["project_repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["repo_id"].as_str())
        .filter_map(|raw| uuid::Uuid::parse_str(raw).ok())
        .map(|id| contract::reference_dir(data_dir, &id))
        .collect();
    profile.with_reference_repos(&references);
    Ok(Some(Confinement::new(profile, paths.home, paths.cache)))
}

/// The sandbox of a job that is not a turn: it writes `workdir` and `home`, and
/// asks nothing of a repository. `raw_path` is the PATH the dev shell gave.
fn job_confinement(
    spec: &Value,
    data_dir: &Path,
    workdir: &Path,
    home: &Path,
    raw_path: &str,
) -> Result<Option<Confinement>> {
    let paths = TurnPaths {
        workdir,
        home,
        artifact_dir: workdir,
        mirror: None,
        cache: None,
    };
    let Some(mut confine) = confinement_without_dev_shell(spec, &paths, data_dir)? else {
        return Ok(None);
    };
    confine.use_dev_shell_path(raw_path);
    Ok(Some(confine))
}

/// The harness resolved to the file the sandbox will run, which the sandbox is
/// then told to show.
fn confine_invocation(
    mut invocation: adapter::Invocation,
    confine: Option<Confinement>,
) -> Result<(adapter::Invocation, Option<Confinement>)> {
    let Some(mut confine) = confine else {
        return Ok((invocation, None));
    };
    invocation.program = confine.with_program(&invocation.program)?;
    Ok((invocation, Some(confine)))
}

/// What a completion says the run ran under: the sandbox's fingerprint, or
/// `off`.
fn sandbox_report(confine: Option<&Confinement>) -> String {
    confine.map_or_else(|| "off".to_string(), Confinement::fingerprint)
}

/// A repository's build cache, `cache/<repo id>`, shared by that repository's
/// runs and by nothing else. Without one a sandboxed `just setup` would fetch
/// every dependency again on every turn.
fn repo_cache(data_dir: &Path, spec: &Value) -> Option<PathBuf> {
    let id = uuid::Uuid::parse_str(spec["repo_id"].as_str()?).ok()?;
    Some(data_dir.join("cache").join(id.to_string()))
}

fn ensure_envrc(checkout: &Path) -> Result<()> {
    let envrc = checkout.join(".envrc");
    if !envrc.exists() {
        std::fs::write(&envrc, "use flake\n")?;
    }
    Ok(())
}

/// An unallowed `.envrc` makes `direnv exec` refuse to run, and the checkout is
/// fresh for every run, so the allow has to happen before the first command.
/// It only hashes the file, so the runner does it itself, into the allow-list a
/// sandboxed run can see (its own home) or the shared one when there is none.
fn allow_envrc(checkout: &Path, confine: Option<&Confinement>) {
    let mut command = std::process::Command::new("direnv");
    command.arg("allow").arg(checkout);
    if let Some(confine) = confine {
        let data_home = confine.direnv_data_home();
        let _ = std::fs::create_dir_all(&data_home);
        command.env("XDG_DATA_HOME", data_home);
    }
    let _ = command.output();
}

/// The agent's environment is the v0 boundary: an allowlist, a scratch home, and
/// a checkout. Nothing from the user's shell comes through.
fn agent_env(
    spec: &Value,
    checkout: &Path,
    data_dir: &Path,
    home: &Path,
    confine: Option<&Confinement>,
) -> Result<Vec<(String, String)>> {
    seed_home(home);
    let checkout = std::fs::canonicalize(checkout).unwrap_or_else(|_| checkout.to_path_buf());
    let checkout = checkout.as_path();

    // Inside the sandbox the confinement has already asked the dev shell, and
    // `apply` below puts the PATH it can see in place of this one.
    let path = match confine {
        Some(_) => String::new(),
        None => dev_shell_path(checkout, None)
            .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default()),
    };
    let mut env: Vec<(String, String)> = vec![
        ("PATH".into(), path),
        ("HOME".into(), home.to_string_lossy().to_string()),
        (
            "TMPDIR".into(),
            std::env::temp_dir().to_string_lossy().to_string(),
        ),
        ("NO_COLOR".into(), "1".into()),
        (
            "HULAHOOP_INPUT".into(),
            spec["input_path"].as_str().unwrap_or_default().into(),
        ),
        (
            "HULAHOOP_CHECKOUT".into(),
            checkout.to_string_lossy().to_string(),
        ),
        (
            "HULAHOOP_RUN_ID".into(),
            spec["run_id"].as_str().unwrap_or_default().into(),
        ),
        (
            "HULAHOOP_AGENT".into(),
            spec["agent_name"].as_str().unwrap_or_default().into(),
        ),
        (
            "HULAHOOP_BASE_BOOKMARK".into(),
            spec["base_bookmark"].as_str().unwrap_or("main").into(),
        ),
        (
            "HULAHOOP_ARTIFACT_DIR".into(),
            spec["artifact_dir"].as_str().unwrap_or_default().into(),
        ),
        // Same allow-list as the runner, so `direnv exec` inside the checkout is
        // authorised even though HOME points at the scratch home.
        (
            "XDG_DATA_HOME".into(),
            data_dir.join("direnv").to_string_lossy().to_string(),
        ),
    ];
    // The fake adapter is a script the developer points at; passing its path
    // through the allowlist keeps `env_clear` honest for real adapters.
    if let Ok(script) = std::env::var("HULAHOOP_FAKE_SCRIPT") {
        env.push(("HULAHOOP_FAKE_SCRIPT".into(), script));
    }
    apply_credential(&mut env, spec, home)?;
    // The commit says who wrote it. jj reads its identity from the environment,
    // so the agent commits under its own name even where the runner's identity is
    // the machine's. The team is named in the workflow, so the commit carries the
    // agent's name: `Test Author` becomes `hulahoop-dev-test-author`.
    let agent_name = spec["commit_agent_name"].as_str();
    env.push((
        "JJ_USER".into(),
        hulahoop_core::commit_name(spec["commit_app_slug"].as_str(), agent_name),
    ));
    env.push((
        "JJ_EMAIL".into(),
        hulahoop_core::commit_email(
            spec["commit_app_id"].as_str(),
            spec["commit_app_slug"].as_str(),
            agent_name,
        ),
    ));
    // An installation token for the run's repository; absent for a repo-less run or a refused mint, because a
    // variable holding an empty credential is worse than one that is not set.
    if let Some(token) = spec["github_token"]
        .as_str()
        .filter(|token| !token.is_empty())
    {
        env.push(("GITHUB_TOKEN".into(), token.to_string()));
        env.push(("GH_TOKEN".into(), token.to_string()));
    }
    // The MCP endpoint and the run token that opens it go together: one without
    // the other is of no use to the agent.
    let mcp_url = spec["mcp_url"].as_str().filter(|url| !url.is_empty());
    let mcp_token = spec["mcp_token"].as_str().filter(|token| !token.is_empty());
    if let (Some(url), Some(token)) = (mcp_url, mcp_token) {
        env.push(("HULAHOOP_MCP_URL".into(), url.to_string()));
        env.push(("HULAHOOP_MCP_TOKEN".into(), token.to_string()));
    }
    if let Some(confine) = confine {
        confine.apply(&mut env);
    }
    Ok(env)
}

/// A run's own harness home, `home/runs/<run id>`, empty, created and made
/// absolute. Runs share the host, so they cannot share a home: one run's
/// connector login would sign another in, its removal would pull the login
/// from under another, and seeding a home clears it under any agent using it.
/// Everything the agent is handed has to be absolute: its working directory is
/// the checkout, so a relative home resolves to nothing and pi reports a
/// missing API key instead of a missing directory. The run id must be a uuid,
/// which also keeps it from naming a path outside `home/runs/`.
fn run_home(data_dir: &Path, run_id: &str) -> Result<PathBuf> {
    let id =
        uuid::Uuid::parse_str(run_id).with_context(|| format!("run id {run_id} is not a uuid"))?;
    let home = data_dir.join("home/runs").join(id.to_string());
    // What a killed runner left under this id belongs to no run now.
    if home.exists() {
        std::fs::remove_dir_all(&home)
            .with_context(|| format!("clearing a stale run home at {}", home.display()))?;
    }
    std::fs::create_dir_all(&home)?;
    Ok(std::fs::canonicalize(&home)?)
}

/// Deletes a run's home once the run is over, after the hand-back has read
/// it. Best effort: what is left goes when the runner next starts.
fn remove_run_home(data_dir: &Path, run_id: &str) {
    if let Ok(id) = uuid::Uuid::parse_str(run_id) {
        let _ = std::fs::remove_dir_all(data_dir.join("home/runs").join(id.to_string()));
    }
}

/// Removes the homes of runs and probes a killed runner left behind. It runs
/// before the runner claims anything, so none of them belongs to live work.
pub fn prune_run_homes(data_dir: &Path) -> usize {
    let mut pruned = 0;
    for kind in ["runs", "preflight"] {
        let Ok(homes) = std::fs::read_dir(data_dir.join("home").join(kind)) else {
            continue;
        };
        for home in homes.flatten() {
            if std::fs::remove_dir_all(home.path()).is_ok() {
                pruned += 1;
            }
        }
    }
    pruned
}

/// The host's own home, where its logins live.
fn host_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where host-login runs of this spec's adapter keep a login their harness
/// refreshed, for the next host-login run: `home/<adapter>`, the home every
/// run of the adapter shared before runs had homes of their own.
fn login_cache(spec: &Value, data_dir: &Path) -> PathBuf {
    let adapter =
        Adapter::parse(spec["adapter"].as_str().unwrap_or_default()).unwrap_or(Adapter::Pi);
    contract::scratch_home(data_dir, adapter)
}

/// Whether the run signs in with a stored connector rather than the host's
/// own login.
fn credential_supplied(spec: &Value) -> bool {
    spec.get("credential").is_some_and(|credential| {
        credential["env"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
            || credential["files"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
    })
}

/// Host-login runs that share the login cache take turns at it.
static LOGIN_CACHE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The host's login as a host-login run started with it, and the cache the
/// run's refresh goes back to.
///
/// A harness that refreshes a subscription's token rewrites its login file,
/// and the provider may rotate the refresh token away with it, so the host's
/// own copy can be the stale one. Each run has a home of its own that goes
/// with the run, so a refresh is kept in the adapter's login cache instead,
/// and the next host-login run starts on it when it is newer than the host's.
struct HostLogin {
    cache: PathBuf,
    seeded: Vec<(&'static str, Option<String>)>,
}

impl HostLogin {
    /// For a run on the host's login, after its home was seeded from the
    /// host: a newer refresh from the cache replaces the host's file. None for
    /// a run on a stored connector, whose login is handed back to the server.
    fn take(spec: &Value, home: &Path, cache: &Path, host: Option<&Path>) -> Option<HostLogin> {
        if credential_supplied(spec) {
            return None;
        }
        let _turn = LOGIN_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if std::fs::create_dir_all(cache).is_ok() {
            // The shared home of an older runner may hold a connector's login;
            // that is no host login to start a run on.
            if cache.join(CONNECTOR_MARKER).exists() {
                for relative in LOGIN_FILES {
                    let _ = remove_home_file(cache, relative);
                }
                let _ = std::fs::remove_file(cache.join(CONNECTOR_MARKER));
            }
            for relative in LOGIN_FILES {
                // Without a host login the run has none: a cached one would
                // outlive the person signing out.
                let Some(host_time) = host
                    .and_then(|host| std::fs::metadata(host.join(relative)).ok())
                    .and_then(|meta| meta.modified().ok())
                else {
                    continue;
                };
                let cached_time = checked_home_path(cache, relative, false)
                    .ok()
                    .flatten()
                    .and_then(|path| std::fs::symlink_metadata(path).ok())
                    .filter(|meta| meta.is_file())
                    .and_then(|meta| meta.modified().ok());
                if cached_time.is_none_or(|cached| cached <= host_time) {
                    continue;
                }
                if let Ok(contents) = read_home_file(cache, relative) {
                    if let Err(error) = replace_home_file(home, relative, &contents) {
                        tracing::warn!(file = relative, %error, "could not start a run on its refreshed login");
                    }
                }
            }
        }
        let seeded = LOGIN_FILES
            .iter()
            .map(|relative| (*relative, read_home_file(home, relative).ok()))
            .collect();
        Some(HostLogin {
            cache: cache.to_path_buf(),
            seeded,
        })
    }

    /// After the run: a login its harness rewrote goes to the cache, for the
    /// next host-login run. One it left alone changes nothing, so a run that
    /// started before another's refresh never puts the older login back.
    fn keep(&self, home: &Path) {
        let _turn = LOGIN_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (relative, seeded) in &self.seeded {
            let Ok(now) = read_home_file(home, relative) else {
                continue;
            };
            if seeded.as_deref() == Some(now.as_str()) {
                continue;
            }
            if let Err(error) = replace_home_file(&self.cache, relative, &now) {
                tracing::warn!(file = relative, %error, "could not keep a refreshed host login");
            }
        }
    }
}

/// Writes `contents` as the login file `relative` under `home`, replacing
/// what is there, through no symlink.
fn replace_home_file(home: &Path, relative: &str, contents: &str) -> Result<()> {
    let path = safe_home_path(home, relative)?;
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    write_private_file(&path, contents)
}

/// The login files a run's credential writes into its home, removed when this
/// goes out of scope — after the hand-back, and on every error path too. A
/// run's home goes with the run, but a Lumi or probe home outlives a failed
/// removal, and a file left behind there must not sign anything else in.
struct LoginFiles {
    home: PathBuf,
    files: Vec<String>,
}

impl LoginFiles {
    fn new(spec: &Value, home: &Path) -> Self {
        let files = spec["credential"]["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file.get(0).and_then(Value::as_str))
            .filter(|relative| LOGIN_FILES.contains(relative))
            .map(str::to_string)
            .collect();
        LoginFiles {
            home: home.to_path_buf(),
            files,
        }
    }
}

impl Drop for LoginFiles {
    fn drop(&mut self) {
        let mut removed = true;
        for relative in &self.files {
            if let Err(error) = remove_home_file(&self.home, relative) {
                removed = false;
                tracing::warn!(file = %relative, %error, "could not remove a run's login file");
            }
        }
        // The marker outlives a failed removal, so the next host-login run
        // still knows to replace what is left.
        if removed && !self.files.is_empty() {
            let _ = std::fs::remove_file(self.home.join(CONNECTOR_MARKER));
        }
    }
}

/// Left in a home while it holds a connector's login. A host-login run that
/// finds it replaces the login files with the host's; without it the home's
/// files came from the host, and a newer one is a refresh worth keeping.
const CONNECTOR_MARKER: &str = ".hulahoop-connector-login";

/// The only files a credential may write, relative to `HOME`.
const LOGIN_FILES: [&str; 2] = [PI_AUTH_FILE, CLAUDE_CREDENTIALS_FILE];
/// A login file is a few hundred bytes; anything this big is not one.
const LOGIN_FILE_CAP: u64 = 64 * 1024;

/// The OAuth login a harness rewrote during the run, when it differs from the
/// one the run was given. The file is read only when it is a plain file inside
/// the home: a symlink could point at a login that is not this connector's.
fn refreshed_login(spec: &Value, home: &Path) -> Option<(Refresh, Value)> {
    let credential = spec.get("credential")?;
    let refresh: Refresh = serde_json::from_value(credential.get("refresh")?.clone()).ok()?;
    if !LOGIN_FILES.contains(&refresh.file.as_str()) {
        return None;
    }
    let written = credential["files"]
        .as_array()?
        .iter()
        .find(|file| file.get(0).and_then(Value::as_str) == Some(refresh.file.as_str()))
        .and_then(|file| file.get(1)?.as_str())
        .and_then(|contents| refresh.entry_in(contents));
    let current = refresh.entry_in(&read_home_file(home, &refresh.file).ok()?)?;
    (written.as_ref() != Some(&current)).then_some((refresh, current))
}

/// Agent runs and Lumi use the same credential boundary. A stored connector
/// wins over inherited host keys, particularly when it represents a subscription.
fn apply_credential(env: &mut Vec<(String, String)>, spec: &Value, home: &Path) -> Result<()> {
    let host_home = std::env::var_os("HOME").map(PathBuf::from);
    apply_credential_from(env, spec, home, host_home.as_deref())
}

/// [`apply_credential`] with the host's home named, so a test can stand one in.
fn apply_credential_from(
    env: &mut Vec<(String, String)>,
    spec: &Value,
    home: &Path,
    host_home: Option<&Path>,
) -> Result<()> {
    if credential_supplied(spec) {
        // A chosen connector must not silently fall back to a different host
        // subscription when the CLI sees an old login in this reused home.
        for relative in LOGIN_FILES {
            remove_home_file(home, relative)?;
        }
    } else {
        // A connector's login a killed runner never removed: start from the
        // host's own files, however new the leftovers look. Without the
        // marker `seed_home` already kept the newer of host and home, which
        // keeps a refresh an earlier host-login run made.
        let leftover = home.join(CONNECTOR_MARKER).exists();
        for relative in LOGIN_FILES.iter().filter(|_| leftover) {
            remove_home_file(home, relative)?;
            let Some(source) = host_home.map(|host| host.join(relative)) else {
                continue;
            };
            if !source.is_file() {
                continue;
            }
            let contents = std::fs::read_to_string(&source)
                .with_context(|| format!("reading the host's {relative}"))?;
            write_private_file(&safe_home_path(home, relative)?, &contents)
                .with_context(|| format!("copying the host's {relative} into the run's home"))?;
        }
        if leftover {
            let _ = std::fs::remove_file(home.join(CONNECTOR_MARKER));
        }
        for key in contract::CREDENTIAL_ENV {
            if let Ok(value) = std::env::var(key) {
                env.push((key.into(), value));
            }
        }
    }
    if let Some(credential) = spec.get("credential") {
        for entry in credential["env"].as_array().into_iter().flatten() {
            if let (Some(name), Some(value)) = (
                entry.get(0).and_then(Value::as_str),
                entry.get(1).and_then(Value::as_str),
            ) {
                env.push((name.to_string(), value.to_string()));
            }
        }
        for entry in credential["files"].as_array().into_iter().flatten() {
            if let (Some(relative), Some(contents)) = (
                entry.get(0).and_then(Value::as_str),
                entry.get(1).and_then(Value::as_str),
            ) {
                if !LOGIN_FILES.contains(&relative) {
                    bail!("invalid credential destination");
                }
                let path = safe_home_path(home, relative)?;
                write_private_file(&path, contents)
                    .with_context(|| format!("writing {relative} into the run's home"))?;
                let marker = home.join(CONNECTOR_MARKER);
                if !marker.exists() {
                    write_private_file(&marker, "")
                        .context("marking the run's home as holding a connector's login")?;
                }
            }
        }
    }
    Ok(())
}

/// A CLI-writable home can contain symlinks left by an earlier run. Keep host
/// credentials under the canonical scratch root and reject symlinked parents.
fn safe_home_path(home: &Path, relative: &str) -> Result<PathBuf> {
    let path = checked_home_path(home, relative, true)?.context("credential path has no parent")?;
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        bail!("symlink in credential path");
    }
    Ok(path)
}

/// `relative` under `home` when every directory on the way is a real directory
/// (no symlink) inside the canonical home. A missing directory is created when
/// `create` is set, and otherwise means there is nothing there: `None`. The
/// last component is not checked; each caller decides what a symlink there
/// means.
fn checked_home_path(home: &Path, relative: &str, create: bool) -> Result<Option<PathBuf>> {
    let root = home.canonicalize()?;
    let parts: Vec<_> = Path::new(relative).components().collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        bail!("invalid home path");
    }
    let mut directory = home.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        directory.push(part);
        match std::fs::symlink_metadata(&directory) {
            Ok(meta) if meta.file_type().is_symlink() => bail!("symlink in credential path"),
            Ok(meta) if !meta.is_dir() => bail!("credential path is not a directory"),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                std::fs::create_dir(&directory)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    if !directory.canonicalize()?.starts_with(&root) {
        bail!("credential path left scratch home");
    }
    Ok(Some(home.join(relative)))
}

/// Remove a login file from a home without following a symlink on the way:
/// a symlinked `.pi` must not lead the removal to the host's own login. A
/// symlink in the file's own place is removed as the link it is.
fn remove_home_file(home: &Path, relative: &str) -> Result<()> {
    let Some(path) = checked_home_path(home, relative, false)? else {
        return Ok(());
    };
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// A login file the harness may have rewritten, read only when it is a plain
/// file inside the home reached through no symlink, and at most
/// [`LOGIN_FILE_CAP`] bytes: the agent controls this directory.
fn read_home_file(home: &Path, relative: &str) -> Result<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let path = checked_home_path(home, relative, false)?.context("no such login file")?;
    let file = std::fs::OpenOptions::new()
        // Non-blocking too, so a FIFO planted in the file's place cannot
        // stall the runner; a regular file reads the same either way.
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(&path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > LOGIN_FILE_CAP {
        bail!("not a login file");
    }
    let mut contents = String::new();
    file.take(LOGIN_FILE_CAP + 1)
        .read_to_string(&mut contents)?;
    if contents.len() as u64 > LOGIN_FILE_CAP {
        bail!("login file too large");
    }
    Ok(contents)
}

/// A credentials file the CLI will read. Owner-only and created exclusively,
/// so a stale hardlink or symlink cannot redirect a host login into the checkout.
pub(crate) fn write_private_file(path: &Path, contents: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .mode(0o600)
        .open(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

/// Remove workspace directories that no run can still be using.
///
/// A runner that is killed mid-run leaves its clone behind, and nothing else knows
/// the directory is garbage. Six hours is longer than any wall clock the loop
/// allows, so a directory older than that belongs to no live run.
pub fn prune_workspace(data_dir: &Path) -> usize {
    const STALE_AFTER_SECS: u64 = 6 * 60 * 60;
    let root = data_dir.join("workspace");
    let mut pruned = 0;
    let Ok(projects) = std::fs::read_dir(&root) else {
        return 0;
    };
    for project in projects.flatten() {
        let Ok(issues) = std::fs::read_dir(project.path()) else {
            continue;
        };
        for issue in issues.flatten() {
            let Ok(runs) = std::fs::read_dir(issue.path()) else {
                continue;
            };
            for run in runs.flatten() {
                let stale = run
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > STALE_AFTER_SECS);
                if stale && std::fs::remove_dir_all(run.path()).is_ok() {
                    pruned += 1;
                }
            }
        }
    }
    pruned
}

/// Environment that makes git and jj send the token, without it ever appearing in
/// `ps` or in a stored remote URL.
fn git_auth(token: &str) -> Vec<(&'static str, String)> {
    use base64::Engine as _;
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
    vec![
        ("GIT_TERMINAL_PROMPT", "0".to_string()),
        ("GIT_CONFIG_COUNT", "1".to_string()),
        (
            "GIT_CONFIG_KEY_0",
            "http.https://github.com/.extraheader".to_string(),
        ),
        ("GIT_CONFIG_VALUE_0", format!("Authorization: Basic {auth}")),
    ]
}

/// The mirror a run or job works from: Hulahoop's own clone of the
/// repository's url, under the data directory. The first use clones into it,
/// later ones fetch. Cloning here keeps the loop out of any working copy the
/// user is using, and lets a private repository work without the token ever
/// being written to disk.
///
/// The job lane and the Lumi lane can both want the same mirror at once, so
/// clones and fetches of one mirror take turns. A clone lands in a temporary
/// directory first and is renamed into place, so a half-done clone is never
/// mistaken for a mirror.
async fn host_repository(spec: &Value) -> Result<PathBuf> {
    let raw = spec["repo_path"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if raw.is_empty() {
        bail!("the server named no mirror for this repository, so there is nothing to work from");
    }
    let path = PathBuf::from(&raw);
    let url = spec["clone_url"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if url.is_empty() {
        bail!("this repository has no url to clone from. Set its url in the project settings.");
    }
    let token = spec["clone_token"].as_str().map(str::to_string);
    let lock = mirror_lock(&path);
    let _turn = lock.lock().await;
    if path.join(".git").exists() || path.join(".jj").exists() {
        let mut command = Command::new("jj");
        command.args(["git", "fetch"]).current_dir(&path);
        if let Some(token) = &token {
            command.envs(git_auth(token));
        }
        let output = output_within(&mut command, NETWORK_TIMEOUT)
            .context("running jj git fetch in the mirror")?;
        if !output.status.success() {
            bail!(
                "fetching the mirror at {} failed: {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        return Ok(path);
    }
    let parent = path
        .parent()
        .context("the mirror path has no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".tmp-{}", uuid::Uuid::now_v7()));
    let mut command = Command::new("jj");
    command
        .args(["git", "clone", "--colocate", "--", &url])
        .arg(&staging);
    if let Some(token) = &token {
        command.envs(git_auth(token));
    }
    let output =
        output_within(&mut command, NETWORK_TIMEOUT).context("running jj git clone for the mirror");
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    if !output.status.success() {
        let _ = std::fs::remove_dir_all(&staging);
        bail!(
            "cloning {url} into the mirror at {} failed: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    // Another runner on this data directory may have finished the same clone
    // first; theirs is as good as this one.
    if std::fs::rename(&staging, &path).is_err() && path.join(".jj").exists() {
        let _ = std::fs::remove_dir_all(&staging);
    } else if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
        bail!(
            "could not move the new clone into the mirror at {}",
            path.display()
        );
    }
    Ok(path)
}

/// Where a repository's README may be, in the order they are tried.
const README_NAMES: [&str; 5] = [
    "README.md",
    "README",
    "README.rst",
    "README.txt",
    "readme.md",
];

/// The lock that makes changes to one mirror take turns inside this runner:
/// clones, fetches, workspaces, carries, bookmarks, pushes, abandons. jj
/// records every one as an operation, and two at once in one repository leave
/// divergent operations behind. One map serves every executor and lane, so
/// concurrent runs, jobs and Lumi all wait on the same lock per mirror.
fn mirror_lock(path: &Path) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: PathLocks<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    path_lock(&LOCKS, path)
}

/// Below this much room for one more run, idle checkouts are asked to give up
/// their build outputs. It is what the server assumes a run with no history
/// needs, so a fresh task can start.
const RECLAIM_BELOW: u64 = 4 << 30;
/// How often a reclaim may run.
const RECLAIM_EVERY: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// The same two limits once the disk is inside the host's reserve: act
/// sooner, and take from a checkout as soon as it has been quiet for a minute.
const RECLAIM_EVERY_WHEN_LOW: std::time::Duration = std::time::Duration::from_secs(30);
const RECLAIM_IDLE_FOR_WHEN_LOW: std::time::Duration = std::time::Duration::from_secs(60);
/// A reclaim that finished this recently counts as tried: if the disk is
/// still critically low after it, there was not enough to take.
const RECLAIM_TRIED_WITHIN: std::time::Duration = std::time::Duration::from_secs(2 * 60);
/// At most one run is stopped for disk in this long.
const STOP_EVERY: std::time::Duration = std::time::Duration::from_secs(60);
/// Kills what is left in a run's control group and removes it, when the run
/// is over however it ended.
struct CloseGroupOnDrop(Arc<Meter>);

impl Drop for CloseGroupOnDrop {
    fn drop(&mut self) {
        self.0.close_group();
    }
}

/// The memory guard takes one step in this long.
const MEMORY_STEP_EVERY: std::time::Duration = std::time::Duration::from_secs(10);
/// Why a run the memory guard stopped ended. The server reads the opening
/// words to know the host cut the run short, and queues it again.
const HOST_OUT_OF_MEMORY: &str = "the host ran out of memory, so this run was stopped: it was the newest one running. It starts again by itself when there is room.";

/// The cores there are to share among runs: the ones the runner may use.
fn host_cores() -> &'static [usize] {
    static CORES: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
    CORES.get_or_init(crate::shares::own_cores)
}

/// The control groups the service was given, when it was given any.
fn run_groups_root() -> Option<&'static crate::shares::Groups> {
    static GROUPS: std::sync::OnceLock<Option<crate::shares::Groups>> = std::sync::OnceLock::new();
    GROUPS.get_or_init(crate::shares::Groups::detect).as_ref()
}

/// Why a run the disk guard stopped ended, as its task shows it.
const DISK_NEARLY_FULL: &str = "the disk is nearly full, so this run was stopped: its checkout had grown the most. Build outputs of idle tasks were removed first and it was not enough; free some space on the host, then retry.";

/// True while a reclaim is walking and removing in the background.
static RECLAIMING: AtomicBool = AtomicBool::new(false);
/// When the last reclaim finished.
static RECLAIM_FINISHED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// What the disk guard should do now.
#[derive(Debug, PartialEq)]
enum DiskGuard {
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
/// reserve, reclaiming has just been tried, and a run is there to stop. The
/// one whose checkout grew most is the one filling the disk.
fn disk_guard(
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
const RECLAIM_IDLE_FOR: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Removes build outputs from checkouts nothing is working in, longest idle
/// first, until `want` bytes are free. A checkout a run or a cleanup holds is
/// skipped, and so is one worked in within `idle_for`. Code, jj state and
/// uncommitted work are never touched; the task rebuilds on its next turn.
pub fn reclaim_idle(
    data_dir: &Path,
    want: u64,
    idle_for: std::time::Duration,
) -> Vec<crate::reclaim::Reclaimed> {
    let mut done = Vec::new();
    let mut freed = 0;
    for (checkout, active) in crate::reclaim::checkouts(data_dir) {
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
        let reclaimed = crate::reclaim::reclaim(&checkout);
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

/// The lock that gives a task's checkout to one run at a time, and keeps a
/// cleanup from deleting it under a run. The server allows one live run per
/// task, but a run it cancelled or declared dead can still be finishing here
/// when the next one, or the cleanup, comes. Taken before a mirror's lock.
fn checkout_lock(path: &Path) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: PathLocks<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    path_lock(&LOCKS, path)
}

/// Held shared by every run with a checkout of the mirror, for the whole
/// run, and alone by forgetting the mirror: its checkouts are workspaces of it.
fn mirror_use(path: &Path) -> Arc<tokio::sync::RwLock<()>> {
    static LOCKS: PathLocks<tokio::sync::RwLock<()>> = std::sync::OnceLock::new();
    path_lock(&LOCKS, path)
}

type PathLocks<L> =
    std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<L>>>>;

/// The one lock `locks` keeps for `path`, shared by every executor and lane.
fn path_lock<L: Default>(locks: &'static PathLocks<L>, path: &Path) -> Arc<L> {
    let mut locks = locks
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks.entry(path.to_path_buf()).or_default().clone()
}

/// A bookmark's name on the remote the mirror was cloned from; empty for no
/// bookmark.
fn on_origin(bookmark: &str) -> String {
    let bookmark = bookmark.trim();
    if bookmark.is_empty() {
        String::new()
    } else {
        format!("{bookmark}@origin")
    }
}

/// The checkout of the task `issue` in project `project`, derived here instead
/// of taken from the server: the runner rebuilds and deletes this directory, so
/// it is only ever one under the data directory's `checkouts/` that it owns.
fn owned_checkout(data_dir: &Path, project: &Value, issue: &Value) -> Result<PathBuf> {
    let id = |value: &Value, what: &str| {
        value
            .as_str()
            .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())
            .with_context(|| format!("the server named no {what} for the task's checkout"))
    };
    let project = id(project, "project")?;
    let issue = id(issue, "task")?;
    let checkout = contract::checkout_dir(data_dir, &project.to_string(), &issue);
    if !contract::is_owned_checkout(data_dir, &checkout) {
        bail!(
            "refusing to use {}: a task checkout must be a real directory under {}",
            checkout.display(),
            data_dir.join("checkouts").display()
        );
    }
    Ok(checkout)
}

/// What the agent is told when moving the task onto the newest base conflicted.
/// Resolving them comes first: a head with conflicts cannot be pushed or merged.
fn conflict_note(landing: &str, conflicts: &[String]) -> String {
    let files = conflicts
        .iter()
        .map(|path| format!("- `{path}`"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "\n\nBefore this turn the loop moved the task's work onto the newest `{landing}`, and these files conflict:\n{files}\n\nIf your turn changes the work, resolve them first: edit each file so it keeps both `{landing}`'s changes and the task's intent, and remove every conflict marker; `jj resolve --list` must print nothing before you finish, or the turn's work is not published. A review judges the work as it will land, conflicts included."
    )
}

/// The dev shell decides what `just`, the compiler, and the test runner are; the
/// agent must see the same ones the suite will.
fn dev_shell_path(checkout: &Path, confine: Option<&Confinement>) -> Option<String> {
    let args = ["exec", ".", "sh", "-c", "printf %s \"$PATH\""];
    let mut command = match confine {
        // The checkout's `.envrc` is code the agent can have written.
        Some(confine) => confine.command(checkout, "direnv", &args).ok()?,
        None => {
            let mut command = std::process::Command::new("direnv");
            command.args(args).current_dir(checkout);
            command
        }
    };
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

/// What a harness may keep in its home under `.pi/agent`: the login and Pi's
/// model catalogue. Settings, packages, extensions, skills, prompts and MCP
/// configuration are the user's own setup and stay on the host.
const PI_HOME_KEEPS: [&str; 2] = ["auth.json", "models-store.json"];
/// What a harness may keep under `.claude`: the login. Claude Code recreates
/// its runtime state; settings, hooks, plugins, skills, agents, commands and
/// `CLAUDE.md` stay on the host.
const CLAUDE_HOME_KEEPS: [&str; 1] = [".credentials.json"];

/// Refresh the host login in a scratch home before each invocation. Both CLIs
/// store credentials under `$HOME`, and subscriptions can rotate their tokens.
/// Everything else a harness would read from its home is cleared, so a run
/// sees only what Hulahoop hands it, never the user's extensions or skills.
fn seed_home(home: &Path) {
    let real_home = std::env::var_os("HOME").map(PathBuf::from);
    seed_home_from(home, real_home.as_deref());
}

/// [`seed_home`] with the host's home named, so a test can stand one in.
fn seed_home_from(home: &Path, real_home: Option<&Path>) {
    let pi_dst = home.join(".pi/agent");
    let claude_dst = home.join(".claude");
    keep_only(home, &pi_dst, &PI_HOME_KEEPS);
    keep_only(home, &claude_dst, &CLAUDE_HOME_KEEPS);
    // Claude Code keeps MCP servers and project trust in `~/.claude.json`.
    for stray in [".claude.json", ".claude.json.backup"] {
        if let Ok(path) = safe_home_path(home, stray) {
            let _ = std::fs::remove_file(path);
        }
    }
    let Some(real_home) = real_home else {
        return;
    };
    let pi_src = real_home.join(".pi/agent");
    if pi_src.exists() {
        let _ = std::fs::create_dir_all(&pi_dst);
        for name in PI_HOME_KEEPS {
            refresh_login(&pi_src.join(name), &pi_dst.join(name), home);
        }
    } else {
        let _ = std::fs::remove_file(pi_dst.join("auth.json"));
    }
    // `nix-direnv` lives in the user's direnv config; without it the agent's fresh
    // home re-evaluates every flake and hammers the GitHub API instead of reusing the
    // cached dev shell.
    let direnv_src = real_home.join(".config/direnv");
    let direnv_dst = home.join(".config/direnv");
    if direnv_src.exists() && !direnv_dst.exists() {
        let _ = std::process::Command::new("cp")
            .arg("-r")
            .arg(&direnv_src)
            .arg(&direnv_dst)
            .output();
    }
    let claude_src = real_home.join(".claude");
    if claude_src.exists() {
        let _ = std::fs::create_dir_all(&claude_dst);
        for name in CLAUDE_HOME_KEEPS {
            refresh_login(&claude_src.join(name), &claude_dst.join(name), home);
        }
    } else {
        let _ = std::fs::remove_file(claude_dst.join(".credentials.json"));
    }
}

/// Remove everything in `dir` but the named entries. A symlinked `dir` (an
/// agent can plant one in its own home) is removed as a link, never followed.
fn keep_only(home: &Path, dir: &Path, keep: &[&str]) {
    let Ok(relative) = dir.strip_prefix(home) else {
        return;
    };
    let Some(relative) = relative.to_str() else {
        return;
    };
    // Walk down from the home: the first link found is removed as a link (its
    // parents are real directories by then), and nothing below it is touched.
    let mut walked = home.to_path_buf();
    for part in Path::new(relative).components() {
        walked.push(part);
        match std::fs::symlink_metadata(&walked) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let _ = std::fs::remove_file(&walked);
                return;
            }
            Ok(meta) if meta.is_dir() => {}
            _ => return,
        }
    }
    let Ok(entries) = std::fs::read_dir(&walked) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if keep.iter().any(|kept| name == std::ffi::OsStr::new(kept)) {
            continue;
        }
        let path = entry.path();
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() => std::fs::remove_dir_all(&path),
            _ => std::fs::remove_file(&path),
        };
        if let Err(error) = removed {
            tracing::warn!(path = %path.display(), %error, "could not clear a harness home entry");
        }
    }
}

fn refresh_login(source: &Path, destination: &Path, home: &Path) {
    let Ok(relative) = destination.strip_prefix(home) else {
        return;
    };
    let Some(relative) = relative.to_str() else {
        return;
    };
    let Ok(path) = safe_home_path(home, relative) else {
        return;
    };
    if !source.exists() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let host_newer = match (std::fs::metadata(source), std::fs::metadata(&path)) {
        (Ok(host), Ok(scratch)) => host.modified().ok() >= scratch.modified().ok(),
        _ => true,
    };
    if !host_newer {
        return;
    }
    if let Ok(contents) = std::fs::read_to_string(source) {
        if path.exists() && std::fs::remove_file(&path).is_err() {
            return;
        }
        let _ = write_private_file(&path, &contents);
    }
}

/// Lumi's output contract is one JSON object `{reply, proposal?}`. A model
/// that wrapped it in a fence, or answered in prose, still gets through: the
/// words become the reply and there is simply no proposal.
/// Never send raw CLI diagnostics to chat: they may contain keys or prompt text.
fn lumi_failure_category(stderr: &str, stdout: &str) -> &'static str {
    let text = format!("{stderr}\n{stdout}").to_lowercase();
    if [
        "unauthorized",
        "authentication",
        "login",
        "invalid api key",
        "api key",
        "oauth",
        "credentials",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        "authentication failed; check the model connector or renew its login"
    } else if ["rate limit", "too many requests", "429"]
        .iter()
        .any(|word| text.contains(word))
    {
        "provider rate limit; try again later"
    } else if ["insufficient quota", "billing", "credit balance"]
        .iter()
        .any(|word| text.contains(word))
    {
        "provider quota or billing issue"
    } else if [
        "model not found",
        "unknown model",
        "invalid model",
        "model is not available",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        "model unavailable; check the selected model"
    } else {
        "the harness reported an error; check its model and connector setup"
    }
}

fn parse_lumi_reply(text: &str) -> Value {
    let trimmed = text.trim();
    let candidate = if trimmed.starts_with("```") {
        trimmed
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim()
    } else {
        trimmed
    };
    // The object may sit inside prose; take the outermost braces.
    let sliced = match (candidate.find('{'), candidate.rfind('}')) {
        (Some(start), Some(end)) if start < end => &candidate[start..=end],
        _ => candidate,
    };
    if let Ok(value) = serde_json::from_str::<Value>(sliced) {
        if value["reply"].is_string() {
            return json!({
                "reply": value["reply"],
                "proposal": value.get("proposal").cloned().unwrap_or(Value::Null),
            });
        }
    }
    json!({ "reply": trimmed, "proposal": Value::Null })
}

#[derive(Default)]
struct Transcript {
    /// Our own words, so an echo of the prompt is never read as an answer.
    forbidden: Vec<String>,
    texts: Vec<String>,
    /// How many of `texts` were said before the agent's last tool call that
    /// did work.
    before_last_tool: usize,
    /// Lines the adapter printed as plain text, for a harness whose output
    /// is not JSON.
    plain: Vec<String>,
}

/// The tools that only record how a turn ends. Calling them is not work, so
/// a handover written before them still closes the turn.
const RESULT_TOOLS: [&str; 4] = ["record_verdict", "ask_question", "name_commit", "save_note"];

/// Whether a tool call named `name` did work, rather than record the turn's
/// result. Harnesses prefix MCP tools with their server's name.
fn is_work_tool(name: &str) -> bool {
    !RESULT_TOOLS.iter().any(|tool| name.ends_with(tool))
}

impl Transcript {
    /// Store a message unless it is an echo of our own prompt.
    fn keep(&mut self, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        if self
            .forbidden
            .iter()
            .any(|needle| !needle.is_empty() && trimmed.contains(needle.trim()))
        {
            return;
        }
        // Claude Code repeats snapshots of a message; keep it once, where it
        // was first said.
        if self.texts.contains(&text) {
            return;
        }
        self.texts.push(text);
    }

    fn mark_tool_call(&mut self) {
        self.before_last_tool = self.texts.len();
    }

    /// What the agent said after its last tool call that did work.
    fn closing(&self) -> &[String] {
        &self.texts[self.before_last_tool.min(self.texts.len())..]
    }

    fn feed(&mut self, line: &str) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        if !trimmed.starts_with('{') {
            self.plain.push(trimmed.to_string());
            return;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            return;
        };
        let kind = value["type"].as_str().unwrap_or_default();

        // pi: `message_end` carries the assistant message; `agent_end` carries the
        // whole conversation. claude: `assistant`/`result`.
        match kind {
            "tool_execution_start" | "tool_execution_end" => {
                if is_work_tool(value["toolName"].as_str().unwrap_or_default()) {
                    self.mark_tool_call();
                }
            }
            "message_end" | "assistant" | "result" => {
                if collect_work_tool_use(&value["message"]) {
                    self.mark_tool_call();
                }
                if let Some(text) = collect_text(&value["message"]) {
                    self.keep(text);
                }
                if let Some(text) = value["result"].as_str() {
                    self.keep(text.to_string());
                }
            }
            "agent_end" => {
                if let Some(messages) = value["messages"].as_array() {
                    for message in messages {
                        if message["role"].as_str() == Some("assistant") {
                            if let Some(text) = collect_text(message) {
                                self.keep(text);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// The handover: the longest message said after the agent's last tool
    /// call that did work, the later one on a tie. A short "Recorded." after
    /// the result calls, or a reply to a stale monitor, is not it. Without
    /// such a message, the last message; without any, the last plain line.
    /// This only chooses what people are shown; nothing is read out of it.
    fn final_text(&self) -> String {
        self.closing()
            .iter()
            .max_by_key(|text| text.chars().count())
            .or_else(|| self.texts.last())
            .cloned()
            .or_else(|| self.plain.last().cloned())
            .unwrap_or_default()
    }

    /// Everything the agent said, messages then plain lines.
    fn haystack(&self) -> String {
        let mut all = self.texts.clone();
        all.extend(self.plain.iter().cloned());
        all.join("\n")
    }
}

/// Whether the message calls a tool that does work: Claude Code's `tool_use`
/// and Pi's `toolCall` blocks, named by `name`.
fn collect_work_tool_use(message: &Value) -> bool {
    message["content"].as_array().is_some_and(|parts| {
        parts.iter().any(|part| {
            matches!(part["type"].as_str(), Some("tool_use" | "toolCall"))
                && is_work_tool(part["name"].as_str().unwrap_or_default())
        })
    })
}

fn collect_text(message: &Value) -> Option<String> {
    match &message["content"] {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let joined = items
                .iter()
                .filter_map(|item| {
                    if item["type"].as_str() == Some("text") {
                        item["text"].as_str().map(str::to_string)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            (!joined.is_empty()).then_some(joined)
        }
        Value::Null => message["text"].as_str().map(str::to_string),
        _ => None,
    }
}

/// Serializes run-log line writes across the stdout and stderr readers.
static LOG_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Reads `stream` line by line, appending each to `log` as `[label] line`, and
/// returns the lines.
fn collect_lines(stream: impl std::io::Read, label: &str, log: Option<&Path>) -> String {
    use std::io::Write;
    let mut collected = String::new();
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        collected.push_str(&line);
        collected.push('\n');
        let Some(path) = log else { continue };
        // One formatted buffer under a lock, so the two streams never
        // interleave inside a line.
        let _held = LOG_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = file.write_all(format!("[{label}] {line}\n").as_bytes());
        }
    }
    collected
}

/// Runs `argv` in its own process group until it exits or its time is up.
/// For a run (`watch`), the group is the run's while it lasts: sampled into
/// the run's measures, and killed when the server stops the run.
fn run_command(
    cwd: &Path,
    argv: &[&str],
    timeout_minutes: i64,
    log: Option<&Path>,
    watch: Option<&RunWatch>,
    confine: Option<&Confinement>,
) -> Result<Outcome> {
    let mut command = match confine {
        Some(confine) => confine.command(cwd, argv[0], &argv[1..])?,
        None => {
            let mut command = std::process::Command::new(argv[0]);
            command.args(&argv[1..]).current_dir(cwd);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
            command
        }
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .with_context(|| format!("running {argv:?}"))?;
    crate::resources::prefer_as_oom_victim(child.id());
    let pid = child.id() as i64;
    if let Some(watch) = watch {
        watch.enter(pid);
        watch.meter.sample(pid);
    }

    // Both pipes are drained at once: a child that fills one while the other
    // is unread would block forever.
    if let Some(path) = log {
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    }
    let drain = |stream: Option<Box<dyn std::io::Read + Send>>, label: &'static str| {
        let log_path = log.map(Path::to_path_buf);
        std::thread::spawn(move || {
            stream
                .map(|stream| collect_lines(stream, label, log_path.as_deref()))
                .unwrap_or_default()
        })
    };
    let stdout_reader = drain(child.stdout.take().map(|s| Box::new(s) as Box<_>), "stdout");
    let stderr_reader = drain(child.stderr.take().map(|s| Box::new(s) as Box<_>), "stderr");

    let deadline = Instant::now() + Duration::from_secs((timeout_minutes as u64) * 60);
    let sample_every = Duration::from_secs(hulahoop_core::HEARTBEAT_INTERVAL_SECS as u64);
    let mut next_sample = Instant::now() + sample_every;
    let mut timed_out = false;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() > deadline {
                    timed_out = true;
                    match watch {
                        Some(watch) => kill_run(pid, &watch.meter),
                        None => kill_group(pid),
                    }
                }
                if let Some(watch) = watch.filter(|_| Instant::now() >= next_sample) {
                    watch.meter.sample(pid);
                    next_sample = Instant::now() + sample_every;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => {
                if let Some(watch) = watch {
                    watch.leave();
                }
                return Err(error.into());
            }
        }
    };
    if let Some(watch) = watch {
        watch.leave();
    }
    let mut output = stdout_reader.join().unwrap_or_default();
    output.push_str(&stderr_reader.join().unwrap_or_default());
    Ok(Outcome {
        exit_code: exit.and_then(|status| status.code()).map(i64::from),
        timed_out,
        error: if timed_out {
            Some(format!(
                "`{}` did not finish within {timeout_minutes} minutes",
                argv.join(" ")
            ))
        } else {
            None
        },
        final_text: output,
        ..Default::default()
    })
}

fn kill_group(pgid: i64) {
    kill_groups(&[pgid]);
}

/// Stops a run: the agent's group `pgid` and every other group its processes
/// were last seen in. A harness starts each command it runs in a group of its
/// own, so signalling the agent's group alone leaves a build running with
/// nothing waiting for it.
fn kill_run(pgid: i64, meter: &Meter) {
    kill_groups(&run_groups(pgid, &meter.groups()));
}

/// The groups to signal for a run: the agent's first, then the others, never
/// the runner's own group or a system one.
fn run_groups(pgid: i64, seen: &[i64]) -> Vec<i64> {
    #[cfg(unix)]
    let own = nix::unistd::getpgrp().as_raw() as i64;
    #[cfg(not(unix))]
    let own = 0;
    let mut groups = vec![pgid];
    for group in seen {
        if *group > 1 && *group != own && !groups.contains(group) {
            groups.push(*group);
        }
    }
    groups.retain(|group| *group > 1 && *group != own);
    groups
}

#[cfg(all(test, unix))]
mod stop_tests {
    use super::run_groups;

    /// Stopping a run signals the agent's group and the groups of what it
    /// started, each once, and never the runner's own.
    #[test]
    fn a_run_is_stopped_group_by_group_but_never_the_runner() {
        let own = nix::unistd::getpgrp().as_raw() as i64;
        assert_eq!(run_groups(100, &[100, 200, 300]), vec![100, 200, 300]);
        assert_eq!(run_groups(100, &[]), vec![100]);
        assert_eq!(run_groups(100, &[200, own, 1, 0, -5, 200]), vec![100, 200]);
        assert!(run_groups(own, &[own]).is_empty());
    }
}

fn kill_groups(groups: &[i64]) {
    #[cfg(unix)]
    {
        use nix::sys::signal::{killpg, Signal};
        use nix::unistd::Pid;
        for pgid in groups {
            let _ = killpg(Pid::from_raw(*pgid as i32), Signal::SIGTERM);
        }
        std::thread::sleep(Duration::from_secs(2));
        for pgid in groups {
            let _ = killpg(Pid::from_raw(*pgid as i32), Signal::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = groups;
    }
}

/// Unused import guard: `Kind` is matched in `vcs`, but the runner also needs to
/// know which template it is looking at when it explains a failure.
#[allow(dead_code)]
fn is_git(kind: &Kind) -> bool {
    matches!(kind, Kind::Git)
}

/// `git@github.com:owner/repo.git` and `https://github.com/owner/repo` name the
/// same repository; the API needs the two halves and refuses anything else.
fn github_remote(remote: &str) -> Result<(String, String)> {
    let trimmed = remote.trim().trim_end_matches(".git").trim_end_matches('/');
    let path = trimmed
        .strip_prefix("git@github.com:")
        .or_else(|| trimmed.strip_prefix("https://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
        .context("pull requests are opened on github.com, and this remote is somewhere else")?;
    let mut parts = path.split('/');
    let owner = parts
        .next()
        .filter(|owner| !owner.is_empty())
        .context("the remote names no owner")?;
    let name = parts
        .next()
        .filter(|name| !name.is_empty())
        .context("the remote names no repository")?;
    Ok((owner.to_string(), name.to_string()))
}

/// The app JWT names the app; the installation token is what can push and open a
/// pull request for one particular repository.
async fn installation_token(
    http: &reqwest::Client,
    jwt: &str,
    owner: &str,
    repo: &str,
) -> Result<String> {
    let response = http
        .get(format!(
            "{}/repos/{owner}/{repo}/installation",
            github_api()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(jwt)
        .send()
        .await
        .context("asking github which installation covers this repository")?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "github would not name the installation for {owner}/{repo} ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    let installation = body["id"]
        .as_i64()
        .context("the installation response had no id")?;
    let response = http
        .post(format!(
            "{}/app/installations/{installation}/access_tokens",
            github_api()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(jwt)
        .json(&json!({}))
        .send()
        .await
        .context("minting an installation token")?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "github refused an installation token ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    body["token"]
        .as_str()
        .map(str::to_string)
        .context("github minted no installation token")
}

/// Push one commit to a new branch. The token travels in the environment rather
/// than the command line, so it is not in `ps` while the push runs.
/// How long the runner waits for GitHub's checks before it reports a timeout, and
/// how often it asks.
const CHECK_WATCH_SECS: u64 = 45 * 60;
const CHECK_POLL_SECS: u64 = 20;

fn push_commit(
    repo_path: &Path,
    token: &str,
    owner: &str,
    repo: &str,
    head: &str,
    branch: &str,
    force: bool,
) -> Result<()> {
    let refspec = if force {
        format!("+{head}:refs/heads/{branch}")
    } else {
        format!("{head}:refs/heads/{branch}")
    };
    let output = output_within(
        Command::new("git")
            .args([
                "push",
                &format!("https://github.com/{owner}/{repo}.git"),
                &refspec,
            ])
            .current_dir(repo_path)
            .envs(git_auth(token)),
        NETWORK_TIMEOUT,
    )
    .context("running git push")?;
    if !output.status.success() {
        bail!(
            "git could not push {branch}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// The pull request already exists, so the change is a body and title refresh.
#[allow(clippy::too_many_arguments)]
async fn update_pull_request(
    http: &reqwest::Client,
    token: &str,
    owner: &str,
    repo: &str,
    number: i64,
    title: &str,
    body: &str,
) -> Result<()> {
    let response = http
        .patch(format!(
            "{}/repos/{owner}/{repo}/pulls/{number}",
            github_api()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(token)
        .json(&json!({ "title": title, "body": body }))
        .send()
        .await
        .context("updating the pull request")?;
    let status = response.status();
    if !status.is_success() {
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        bail!(
            "github refused the pull request update ({status}): {}",
            answer["message"].as_str().unwrap_or("no reason given")
        );
    }
    Ok(())
}

/// Polls the checks GitHub runs on the head, and the reviews the team has left.
/// Ready means: every check concluded without a failure, and nobody is still
/// asking for changes.
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn job_watch_checks(spec: &Value) -> Result<Value> {
    let pull = &spec["pull_request"];
    let number = pull["number"]
        .as_i64()
        .context("watching checks needs a pull request number")?;
    let sha = pull["sha"]
        .as_str()
        .filter(|sha| !sha.is_empty())
        .context("watching checks needs the head revision")?
        .to_string();
    let token = pull["app_token"].as_str().context(
        "no GitHub app is stored, or its key cannot sign, so the loop cannot read the checks",
    )?;
    let remote = spec["remote_url"]
        .as_str()
        .context("this repository has no origin remote, so there are no checks to read")?;
    let (owner, name) = github_remote(remote)?;
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let installation = installation_token(&http, token, &owner, &name).await?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(CHECK_WATCH_SECS);
    loop {
        let checks = http
            .get(format!(
                "{}/repos/{owner}/{name}/commits/{sha}/check-runs?per_page=100",
                github_api()
            ))
            .header("accept", "application/vnd.github+json")
            .header("user-agent", "hulahoop")
            .bearer_auth(&installation)
            .send()
            .await
            .context("reading the check runs")?;
        let status = checks.status();
        let answer: Value = checks.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            bail!(
                "github refused the check runs ({status}): {}",
                answer["message"].as_str().unwrap_or("no reason given")
            );
        }
        let runs = answer["check_runs"].as_array().cloned().unwrap_or_default();
        let pending = runs
            .iter()
            .filter(|check| check["status"].as_str() != Some("completed"))
            .count();
        let failing: Vec<String> = runs
            .iter()
            .filter(|check| {
                matches!(
                    check["conclusion"].as_str(),
                    Some("failure")
                        | Some("timed_out")
                        | Some("cancelled")
                        | Some("action_required")
                )
            })
            .filter_map(|check| check["name"].as_str().map(str::to_string))
            .collect();
        if !failing.is_empty() {
            return Ok(json!({
                "sha": sha,
                "number": number,
                "conclusion": "failure",
                "failing": failing,
                "change_requests": open_change_requests(&http, &installation, &owner, &name, number).await?,
            }));
        }
        if pending == 0 && !runs.is_empty() {
            let requests =
                open_change_requests(&http, &installation, &owner, &name, number).await?;
            if requests.is_empty() {
                return Ok(json!({
                    "sha": sha,
                    "number": number,
                    "conclusion": "success",
                    "failing": Vec::<String>::new(),
                    "change_requests": Vec::<String>::new(),
                }));
            }
            return Ok(json!({
                "sha": sha,
                "number": number,
                "conclusion": "changes requested",
                "failing": Vec::<String>::new(),
                "change_requests": requests,
            }));
        }
        if std::time::Instant::now() > deadline {
            return Ok(json!({
                "sha": sha,
                "number": number,
                "conclusion": "timeout",
                "failing": Vec::<String>::new(),
                "change_requests": Vec::<String>::new(),
                "pending": pending,
            }));
        }
        tokio::time::sleep(std::time::Duration::from_secs(CHECK_POLL_SECS)).await;
    }
}

/// The people still asking for changes on the pull request. A resolved thread does
/// not clear the `CHANGES_REQUESTED` state, so this reads the latest review per
/// author and counts only those that are still the last word.
async fn open_change_requests(
    http: &reqwest::Client,
    token: &str,
    owner: &str,
    repo: &str,
    number: i64,
) -> Result<Vec<String>> {
    let response = http
        .get(format!(
            "{}/repos/{owner}/{repo}/pulls/{number}/reviews?per_page=100",
            github_api()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(token)
        .send()
        .await
        .context("reading the reviews")?;
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    let reviews = answer.as_array().cloned().unwrap_or_default();
    let mut latest: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for review in &reviews {
        let author = review["user"]["login"].as_str().unwrap_or("someone");
        let state = review["state"].as_str().unwrap_or("");
        if state == "COMMENTED" {
            continue;
        }
        latest.insert(author.to_string(), state.to_string());
    }
    Ok(latest
        .into_iter()
        .filter(|(_, state)| state == "CHANGES_REQUESTED")
        .map(|(author, _)| author)
        .collect())
}

/// A review the app cannot file on its own pull request still has to be visible,
/// so it is posted as a comment carrying the same verdict.
async fn comment_on_pull_request(
    http: &reqwest::Client,
    token: &str,
    owner: &str,
    repo: &str,
    number: i64,
    event: &str,
    body: &str,
) -> Result<Value> {
    let headline = if event == "APPROVE" {
        "**Reviewer verdict: approved**"
    } else {
        "**Reviewer verdict: changes requested**"
    };
    let response = http
        .post(format!(
            "{}/repos/{owner}/{repo}/issues/{number}/comments",
            github_api()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(token)
        .json(&json!({ "body": format!("{headline}\n\n{body}") }))
        .send()
        .await
        .context("posting the verdict as a comment")?;
    let status = response.status();
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "github refused the verdict comment ({status}): {}",
            answer["message"].as_str().unwrap_or("no reason given")
        );
    }
    Ok(json!({
        "number": number,
        "comment_id": answer["id"].as_i64(),
        "via": "comment",
    }))
}

/// The reviewer's verdict as a GitHub review, so the pull request carries who
/// approved it instead of appearing approved by nobody.
async fn job_review_pr(spec: &Value) -> Result<Value> {
    let pull = &spec["pull_request"];
    let number = pull["number"]
        .as_i64()
        .context("the review needs a pull request number")?;
    let token = pull["app_token"].as_str().context(
        "no GitHub app is stored, or its key cannot sign, so the loop cannot review as itself",
    )?;
    let remote = spec["remote_url"]
        .as_str()
        .context("this repository has no origin remote, so there is no pull request to review")?;
    let (owner, name) = github_remote(remote)?;
    let verdict = pull["verdict"].as_str().unwrap_or("changes_requested");
    let event = if verdict == "approved" {
        "APPROVE"
    } else {
        "REQUEST_CHANGES"
    };
    let body = pull["body"].as_str().unwrap_or("");
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let installation = installation_token(&http, token, &owner, &name).await?;
    let response = http
        .post(format!(
            "{}/repos/{owner}/{name}/pulls/{number}/reviews",
            github_api()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(&installation)
        .json(&json!({ "event": event, "body": body }))
        .send()
        .await
        .context("posting the review")?;
    let status = response.status();
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let detail = answer["errors"]
            .as_array()
            .map(|errors| {
                errors
                    .iter()
                    .filter_map(|error| {
                        // `errors` is an array of strings for a review refusal and an
                        // array of objects elsewhere, so accept both shapes.
                        error
                            .as_str()
                            .or_else(|| error["message"].as_str())
                            .map(str::to_string)
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .filter(|text| !text.is_empty())
            .or_else(|| answer["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| "no reason given".to_string());
        // GitHub refuses a review on a pull request the same identity opened, and
        // every branch here is pushed by the one app. The verdict still belongs on
        // the pull request, so it goes as a comment instead of vanishing.
        if detail.contains("your own pull request") {
            return comment_on_pull_request(
                &http,
                &installation,
                &owner,
                &name,
                number,
                event,
                body,
            )
            .await;
        }
        bail!("github refused the review ({status}): {detail}");
    }
    Ok(json!({
        "number": number,
        "review_id": answer["id"].as_i64(),
        "state": answer["state"].as_str(),
    }))
}

struct PullRequest<'a> {
    token: &'a str,
    owner: &'a str,
    repo: &'a str,
    branch: &'a str,
    base: &'a str,
    title: &'a str,
    body: &'a str,
}

async fn open_pull_request(http: &reqwest::Client, pull: PullRequest<'_>) -> Result<(String, i64)> {
    let PullRequest {
        token,
        owner,
        repo,
        branch,
        base,
        title,
        body,
    } = pull;
    let response = http
        .post(format!("{}/repos/{owner}/{repo}/pulls", github_api()))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(token)
        .json(&json!({
            "title": title,
            "head": branch,
            "base": base,
            "body": body,
        }))
        .send()
        .await
        .context("opening the pull request")?;
    let status = response.status();
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "github refused the pull request ({status}): {}",
            answer["message"].as_str().unwrap_or("no reason given")
        );
    }
    let url = answer["html_url"]
        .as_str()
        .context("the pull request response had no url")?
        .to_string();
    let number = answer["number"].as_i64().unwrap_or_default();
    Ok((url, number))
}

/// Write the agent's skills into the checkout, where the harness can open the one
/// its description calls for.
///
/// They live under `.hulahoop/`, which every repository the loop works in ignores:
/// a file the agent was given to read is not part of the change it is making, so it
/// must not show up in the diff, in the commit, or in a review.
/// What the server reports for a run's end, from how the agent process ended.
fn run_status(outcome: &Outcome) -> &'static str {
    if outcome.timed_out {
        "timed_out"
    } else if outcome.exit_code == Some(0) && outcome.error.is_none() {
        "succeeded"
    } else {
        "failed"
    }
}

/// A cut applied to one field of a completion.
type Trim = fn(&str, usize) -> String;

/// The text fields of a completion, cut to the core limits: the start of a
/// closing message or question, the end of an error or transcript. The plan
/// and diff get room of their own; the diff is cut at a file boundary.
fn trim_completion(mut completion: Value) -> Value {
    use hulahoop_core::{
        cap_patch, trim_tail, trim_text, COMPLETION_DIFF_LIMIT, COMPLETION_PATHS_LIMIT,
        COMPLETION_PLAN_LIMIT, COMPLETION_TEXT_LIMIT,
    };
    let fields: [(&str, Trim, usize); 5] = [
        ("body", trim_text, COMPLETION_TEXT_LIMIT),
        ("plan", trim_text, COMPLETION_PLAN_LIMIT),
        ("diff", cap_patch, COMPLETION_DIFF_LIMIT),
        ("error", trim_tail, COMPLETION_TEXT_LIMIT),
        ("transcript", trim_tail, COMPLETION_TEXT_LIMIT),
    ];
    for (field, trim, limit) in fields {
        if let Some(text) = completion[field].as_str() {
            completion[field] = Value::String(trim(text, limit));
        }
    }
    if let Some(paths) = completion["changed_paths"].as_array_mut() {
        paths.truncate(COMPLETION_PATHS_LIMIT);
    }
    completion
}

/// How much of the closing message a minimal completion keeps.
const MINIMAL_BODY_CHARS: usize = 2000;

/// How many changed paths a minimal completion keeps.
const MINIMAL_PATHS: usize = 200;

/// What a completion keeps when the full one was refused as too large: the
/// status, whether the turn was reminded, the commit and the metering, with no diff and no
/// plan, and a note saying the rest was dropped.
fn minimal_completion(completion: &Value) -> Value {
    let mut minimal = completion.clone();
    let object = minimal.as_object_mut().expect("a completion is an object");
    object.remove("transcript");
    object.insert("diff".into(), json!(""));
    object.insert("plan".into(), Value::Null);
    if let Some(paths) = object
        .get_mut("changed_paths")
        .and_then(Value::as_array_mut)
    {
        paths.truncate(MINIMAL_PATHS);
    }
    let original = completion["body"].as_str().unwrap_or_default();
    let kept: String = original.chars().take(MINIMAL_BODY_CHARS).collect();
    object.insert(
        "body".into(),
        json!(format!(
            "[the rest of this completion was dropped: the server refused it as too large]\n\n{kept}"
        )),
    );
    if let Some(text) = completion["error"].as_str() {
        object.insert(
            "error".into(),
            json!(hulahoop_core::trim_tail(text, MINIMAL_BODY_CHARS)),
        );
    }
    minimal
}

/// The last lines of the agent's stream, for the server to diagnose a turn
/// that said nothing.
fn transcript_tail(outcome: &Outcome) -> String {
    outcome
        .lines
        .iter()
        .rev()
        .take(40)
        .rev()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the server sent a run for a task with no repository. Such a run has
/// no checkout to make: the server says so with `checkout: "none"`.
fn is_repo_less(spec: &Value) -> bool {
    spec["checkout"].as_str() == Some("none")
}

/// A fresh, empty working directory for a repo-less run, private to it:
/// `data_dir/scratch/<run_id>`. Anything left from an earlier attempt with the
/// same id is cleared first, so the agent always starts from nothing. The run id
/// must be a uuid, which also keeps it from naming a path outside `scratch/`.
fn prepare_scratch(data_dir: &Path, run_id: &str) -> Result<PathBuf> {
    let id =
        uuid::Uuid::parse_str(run_id).with_context(|| format!("run id {run_id} is not a uuid"))?;
    let dir = contract::scratch_dir(data_dir, &id);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("clearing a stale scratch directory at {}", dir.display()))?;
    }
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("creating the scratch directory {}", dir.display()))?;
    Ok(dir)
}

/// Deletes a task's checkout once no turn will use it: the workspace is
/// forgotten in the mirror and its directory removed. The path is derived from
/// the project and task ids in the payload, and only a real directory below the
/// data directory's `checkouts/` may go this way, so a wrong payload cannot
/// delete anything else. A checkout that is already gone is not an error:
/// there is nothing left to do.
fn job_cleanup(data_dir: &Path, spec: &Value) -> Result<Value> {
    let payload = &spec["payload"];
    let checkout = owned_checkout(data_dir, &payload["project_id"], &payload["issue_id"])?;
    let mirror = PathBuf::from(spec["repo_path"].as_str().unwrap_or_default().trim());
    match Vcs::detect(&mirror) {
        Ok(mirror) => mirror.remove_workspace(&checkout)?,
        Err(_) => {
            if checkout.exists() {
                std::fs::remove_dir_all(&checkout)
                    .with_context(|| format!("removing {}", checkout.display()))?;
            }
        }
    }
    Ok(json!({ "removed": checkout }))
}

/// Deletes a repository's mirror after its url changed, so the next job or
/// run clones the new url instead of fetching the old one. Only a
/// `mirrors/<repository id>` directory may go this way: the mirror the server
/// names has to be exactly that, an absolute path with no `..` in it, and
/// without a name the one under this runner's data directory is used. A mirror
/// that is already gone is not an error.
async fn job_forget_mirror(data_dir: &Path, spec: &Value) -> Result<Value> {
    use std::path::Component;
    let id = spec["repo_id"]
        .as_str()
        .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())
        .context("the server named no repository whose mirror to forget")?;
    let named = spec["repo_path"].as_str().unwrap_or_default().trim();
    let mirror = if named.is_empty() {
        contract::mirror_dir(data_dir, &id)
    } else {
        PathBuf::from(named)
    };
    let plain = mirror
        .components()
        .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
    if !mirror.is_absolute()
        || !plain
        || !mirror.ends_with(Path::new("mirrors").join(id.to_string()))
    {
        bail!(
            "refusing to delete {}: a mirror is mirrors/<repository id> under the data directory",
            mirror.display()
        );
    }
    // Every run with a checkout of the mirror finishes first.
    let in_use = mirror_use(&mirror);
    let _alone = in_use.write().await;
    let lock = mirror_lock(&mirror);
    let _turn = lock.lock().await;
    match std::fs::symlink_metadata(&mirror) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&mirror)
            .with_context(|| format!("removing {}", mirror.display()))?,
        Ok(_) => std::fs::remove_file(&mirror)
            .with_context(|| format!("removing {}", mirror.display()))?,
        Err(_) => {}
    }
    // The repository's build cache and reference copy go with it: they were
    // only ever for its runs.
    let _ = std::fs::remove_dir_all(data_dir.join("cache").join(id.to_string()));
    let _ = std::fs::remove_dir_all(contract::reference_dir(data_dir, &id));
    Ok(json!({ "removed": mirror }))
}

/// Lands a merge made without a pull request: the repository's base bookmark
/// moves forward to the merged head in the mirror and is pushed to the remote,
/// so the next fetch finds the merge there instead of undoing it. A base that
/// moved on since the head was made cannot be moved to it without dropping
/// work, so that is refused and reported.
fn job_land(repo_path: &Path, spec: &Value) -> Result<Value> {
    let base = spec["base_bookmark"].as_str().unwrap_or("main").trim();
    let revision = spec["payload"]["revision"]
        .as_str()
        .unwrap_or_default()
        .trim();
    if base.is_empty() || revision.is_empty() {
        bail!("a landing needs the repository's base bookmark and the merged revision");
    }
    let vcs = Vcs::detect(repo_path)?;
    let landed = vcs.advance_bookmark(base, revision).with_context(|| {
        format!("{base} could not move forward to {revision}; it has work the merged head does not")
    })?;
    let mut command = Command::new("jj");
    command
        .args(["git", "push", "--bookmark", base])
        .current_dir(repo_path);
    if let Some(token) = spec["clone_token"].as_str() {
        command.envs(git_auth(token));
    }
    let output = output_within(&mut command, NETWORK_TIMEOUT).context("running jj git push")?;
    if !output.status.success() {
        bail!(
            "pushing {base} to the repository's remote failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(json!({ "base_revision": landed }))
}

/// Deletes a repo-less run's scratch directory. Best effort: a leftover is
/// cleared by `prepare_scratch` the next time the id is used.
fn remove_scratch(data_dir: &Path, run_id: &str) {
    if let Ok(id) = uuid::Uuid::parse_str(run_id) {
        let _ = std::fs::remove_dir_all(contract::scratch_dir(data_dir, &id));
    }
}

fn write_skills(spec: &Value, checkout: &Path) -> Result<()> {
    // The checkout is reused across turns, and the agent of an earlier turn may
    // have had other skills: only this turn's agent's skills are left in it.
    let root = checkout.join(".hulahoop").join("skills");
    match std::fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&root)?,
        Ok(_) => std::fs::remove_file(&root)?,
        Err(_) => {}
    }
    let Some(skills) = spec["skills"].as_array() else {
        return Ok(());
    };
    for skill in skills {
        let name = skill["name"].as_str().unwrap_or_default().trim();
        let body = skill["body"].as_str().unwrap_or_default();
        if name.is_empty() || body.trim().is_empty() {
            continue;
        }
        let dir = checkout
            .join(".hulahoop")
            .join("skills")
            .join(slugify(name));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("SKILL.md"), body)?;
    }
    Ok(())
}

/// Writes the notes the prompt's index lists into `.hulahoop/memory/`. The
/// directory is rebuilt each turn, so a note forgotten since the last turn is
/// gone from a reused checkout.
fn write_memories(spec: &Value, checkout: &Path) -> Result<()> {
    let root = checkout.join(".hulahoop").join("memory");
    match std::fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&root)?,
        Ok(_) => std::fs::remove_file(&root)?,
        Err(_) => {}
    }
    let Some(notes) = spec["memories"].as_array() else {
        return Ok(());
    };
    std::fs::create_dir_all(&root)?;
    for note in notes {
        // The name comes from the server, but never let it leave the directory.
        let file = note["file"].as_str().unwrap_or_default();
        let Some(name) = Path::new(file).file_name() else {
            continue;
        };
        std::fs::write(root.join(name), note["body"].as_str().unwrap_or_default())?;
    }
    Ok(())
}

#[cfg(test)]
mod write_memories_tests {
    use super::write_memories;

    #[test]
    fn notes_are_written_and_a_forgotten_one_is_cleared() {
        let dir = std::env::temp_dir().join(format!("hulahoop-memory-{}", uuid::Uuid::now_v7()));
        let old = dir.join(".hulahoop/memory/9-old.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "old").unwrap();
        let spec = serde_json::json!({ "memories": [
            { "file": "1-a.md", "body": "# A" },
            { "file": "../../escape.md", "body": "x" },
        ]});
        write_memories(&spec, &dir).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join(".hulahoop/memory/1-a.md")).unwrap(),
            "# A"
        );
        assert!(dir.join(".hulahoop/memory/escape.md").exists());
        assert!(!dir.join("escape.md").exists());
        assert!(!old.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_spec_without_memories_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("hulahoop-nomem-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        write_memories(&serde_json::json!({}), &dir).unwrap();
        assert!(!dir.join(".hulahoop/memory").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod lumi_auth_tests {
    use super::{
        apply_credential, apply_credential_from, lumi_failure_category, read_home_file,
        refresh_login, refreshed_login, remove_home_file, seed_home_from, HostLogin, LoginFiles,
        CONNECTOR_MARKER,
    };
    use serde_json::json;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hulahoop-{name}-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    /// A connector's login is gone once its run is over, and a host-login run
    /// after it starts on the host's own file — even when a killed runner left
    /// the connector's file behind, newer than the host's.
    #[test]
    fn a_connector_login_never_outlives_its_run() {
        let root = temp("leftover");
        let host = root.join("host");
        let home = root.join("home");
        std::fs::create_dir_all(host.join(".pi/agent")).unwrap();
        std::fs::create_dir_all(host.join(".claude")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(host.join(".pi/agent/auth.json"), "host-pi-login").unwrap();
        std::fs::write(host.join(".claude/.credentials.json"), "host-claude-login").unwrap();

        let connector = json!({ "credential": { "env": [], "files": [
            [".pi/agent/auth.json", "{\"opencode-go\":{\"type\":\"api_key\",\"key\":\"k\"}}"],
            [".claude/.credentials.json", "{\"claudeAiOauth\":{}}"],
        ]}});
        let login = LoginFiles::new(&connector, &home);
        apply_credential_from(&mut Vec::new(), &connector, &home, Some(&host)).unwrap();
        assert!(std::fs::read_to_string(home.join(".pi/agent/auth.json"))
            .unwrap()
            .contains("opencode-go"));
        drop(login);
        assert!(!home.join(".pi/agent/auth.json").exists());
        assert!(!home.join(".claude/.credentials.json").exists());

        // A killed runner never dropped its guard: the connector's files are
        // still here and newer than the host's.
        apply_credential_from(&mut Vec::new(), &connector, &home, Some(&host)).unwrap();
        let empty = json!({ "credential": { "env": [], "files": [] }});
        apply_credential_from(&mut Vec::new(), &empty, &home, Some(&host)).unwrap();
        assert_eq!(
            std::fs::read_to_string(home.join(".pi/agent/auth.json")).unwrap(),
            "host-pi-login"
        );
        assert_eq!(
            std::fs::read_to_string(home.join(".claude/.credentials.json")).unwrap(),
            "host-claude-login"
        );

        // With no host login at all, the run has none either.
        std::fs::remove_file(host.join(".pi/agent/auth.json")).unwrap();
        apply_credential_from(&mut Vec::new(), &connector, &home, Some(&host)).unwrap();
        apply_credential_from(&mut Vec::new(), &empty, &home, Some(&host)).unwrap();
        assert!(!home.join(".pi/agent/auth.json").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A host-login run whose CLI refreshed the token leaves the newer login in
    /// the home. The next host-login run keeps it: the host's copy holds a
    /// refresh token the provider may already have rotated away.
    #[test]
    fn a_host_login_refresh_survives_the_next_host_login_run() {
        let root = temp("host-refresh");
        let host = root.join("host");
        let home = root.join("home");
        std::fs::create_dir_all(host.join(".pi/agent")).unwrap();
        std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
        std::fs::write(host.join(".pi/agent/auth.json"), "host-pi-login").unwrap();
        std::fs::write(home.join(".pi/agent/auth.json"), "refreshed-in-a-run").unwrap();

        let empty = json!({ "credential": { "env": [], "files": [] }});
        apply_credential_from(&mut Vec::new(), &empty, &home, Some(&host)).unwrap();
        assert_eq!(
            std::fs::read_to_string(home.join(".pi/agent/auth.json")).unwrap(),
            "refreshed-in-a-run"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// Runs have homes of their own that go with them, so a host-login run's
    /// refresh is kept in the adapter's cache: the next host-login run starts
    /// on it while it is newer than the host's file, a run that left its login
    /// alone never puts an older one back, and a connector's login never gets
    /// there.
    #[test]
    fn a_host_login_refresh_outlives_the_run_home() {
        let root = temp("host-cache");
        let (host, cache) = (root.join("host"), root.join("cache"));
        let home = |name: &str| {
            let home = root.join(name);
            std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
            home
        };
        let set_time = |path: &std::path::Path, seconds: u64| {
            let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
                .unwrap();
        };
        let auth = ".pi/agent/auth.json";
        std::fs::create_dir_all(host.join(".pi/agent")).unwrap();
        std::fs::write(host.join(auth), "host-login").unwrap();
        set_time(&host.join(auth), 1_000);
        let host_login = json!({ "credential": { "env": [], "files": [] }});

        // The first run starts on the host's file and its harness refreshes it.
        let first = home("first");
        std::fs::write(first.join(auth), "host-login").unwrap();
        let kept = HostLogin::take(&host_login, &first, &cache, Some(&host)).unwrap();
        assert_eq!(
            std::fs::read_to_string(first.join(auth)).unwrap(),
            "host-login"
        );
        std::fs::write(first.join(auth), "refreshed").unwrap();
        kept.keep(&first);
        assert_eq!(
            std::fs::read_to_string(cache.join(auth)).unwrap(),
            "refreshed"
        );
        set_time(&cache.join(auth), 2_000);

        // The next run starts on the refresh; leaving it alone keeps it.
        let second = home("second");
        std::fs::write(second.join(auth), "host-login").unwrap();
        let kept = HostLogin::take(&host_login, &second, &cache, Some(&host)).unwrap();
        assert_eq!(
            std::fs::read_to_string(second.join(auth)).unwrap(),
            "refreshed"
        );
        kept.keep(&second);
        assert_eq!(
            std::fs::read_to_string(cache.join(auth)).unwrap(),
            "refreshed"
        );

        // A person signing in again on the host makes the host's file newer.
        std::fs::write(host.join(auth), "signed-in-again").unwrap();
        set_time(&host.join(auth), 3_000);
        let third = home("third");
        std::fs::write(third.join(auth), "signed-in-again").unwrap();
        HostLogin::take(&host_login, &third, &cache, Some(&host)).unwrap();
        assert_eq!(
            std::fs::read_to_string(third.join(auth)).unwrap(),
            "signed-in-again"
        );

        // A connector run has nothing to do with the cache.
        let connector = json!({ "credential": { "env": [], "files": [[auth, "connector"]] }});
        assert!(HostLogin::take(&connector, &home("fourth"), &cache, Some(&host)).is_none());

        // The shared home of an older runner holding a connector's login is
        // no host login to start on.
        std::fs::write(cache.join(CONNECTOR_MARKER), "").unwrap();
        std::fs::write(cache.join(auth), "old-connector").unwrap();
        set_time(&cache.join(auth), 9_000);
        let fifth = home("fifth");
        std::fs::write(fifth.join(auth), "signed-in-again").unwrap();
        HostLogin::take(&host_login, &fifth, &cache, Some(&host)).unwrap();
        assert_eq!(
            std::fs::read_to_string(fifth.join(auth)).unwrap(),
            "signed-in-again"
        );
        assert!(!cache.join(auth).exists() && !cache.join(CONNECTOR_MARKER).exists());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A harness home holds the login and Pi's model catalogue, nothing of the
    /// user's own setup — also when an earlier version copied it in, or an
    /// agent planted a link to the host's directory.
    #[test]
    fn a_harness_home_keeps_only_the_login() {
        let root = temp("clean-home");
        let host = root.join("host");
        let home = root.join("home");
        for dir in [".pi/agent/npm", ".pi/agent/skills/x", ".claude/plugins"] {
            std::fs::create_dir_all(host.join(dir)).unwrap();
        }
        for (file, text) in [
            (".pi/agent/auth.json", "pi-login"),
            (".pi/agent/models-store.json", "catalogue"),
            (".pi/agent/settings.json", "{\"packages\":[\"npm:x\"]}"),
            (".pi/agent/AGENTS.md", "personal"),
            (".claude/.credentials.json", "claude-login"),
            (".claude/settings.json", "{\"hooks\":{}}"),
            (".claude/CLAUDE.md", "personal"),
        ] {
            std::fs::write(host.join(file), text).unwrap();
        }
        // What an earlier version (or the harness itself) left in the home.
        std::fs::create_dir_all(home.join(".pi/agent/npm/node_modules")).unwrap();
        std::fs::write(home.join(".pi/agent/settings.json"), "old").unwrap();
        std::fs::create_dir_all(home.join(".claude/skills/y")).unwrap();
        std::fs::write(home.join(".claude.json"), "{\"mcpServers\":{}}").unwrap();

        seed_home_from(&home, Some(&host));
        let names = |dir: &str| {
            let mut names: Vec<String> = std::fs::read_dir(home.join(dir))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(".pi/agent"), ["auth.json", "models-store.json"]);
        assert_eq!(names(".claude"), [".credentials.json"]);
        assert!(!home.join(".claude.json").exists());
        assert_eq!(
            std::fs::read_to_string(home.join(".pi/agent/auth.json")).unwrap(),
            "pi-login"
        );

        // A planted link to the host's `.pi` goes as a link; the host keeps
        // everything it had.
        #[cfg(unix)]
        {
            std::fs::remove_dir_all(home.join(".pi")).unwrap();
            std::os::unix::fs::symlink(host.join(".pi"), home.join(".pi")).unwrap();
            seed_home_from(&home, Some(&host));
            assert!(host.join(".pi/agent/settings.json").exists());
            assert!(host.join(".pi/agent/npm").exists());
            assert!(!std::fs::symlink_metadata(home.join(".pi"))
                .unwrap()
                .file_type()
                .is_symlink());
            assert_eq!(names(".pi/agent"), ["auth.json", "models-store.json"]);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// The agent owns its home. A symlinked `.pi` pointing at the host's login
    /// is neither handed back as the connector's login nor deleted through.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_login_directory_is_neither_read_nor_removed_through() {
        let root = temp("symlinked");
        let host = root.join("host");
        let home = root.join("home");
        std::fs::create_dir_all(host.join(".pi/agent")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let host_login = json!({"openai-codex": {"type": "oauth", "access": "host", "refresh": "host", "expires": 9}});
        std::fs::write(host.join(".pi/agent/auth.json"), host_login.to_string()).unwrap();
        std::os::unix::fs::symlink(host.join(".pi"), home.join(".pi")).unwrap();

        let spec = json!({ "credential": {
            "env": [],
            "files": [[".pi/agent/auth.json", "{}"]],
            "refresh": {"connector": "codex-sub", "row": uuid::Uuid::now_v7(), "file": ".pi/agent/auth.json",
                        "key": "openai-codex", "format": "pi"},
        }});
        assert!(refreshed_login(&spec, &home).is_none());
        assert!(remove_home_file(&home, ".pi/agent/auth.json").is_err());
        assert!(apply_credential_from(&mut Vec::new(), &spec, &home, None).is_err());
        drop(LoginFiles::new(&spec, &home));
        assert!(
            host.join(".pi/agent/auth.json").exists(),
            "the host login stays"
        );

        // A symlink in the file's own place is removed as a link.
        std::fs::remove_file(home.join(".pi")).unwrap();
        std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
        std::os::unix::fs::symlink(
            host.join(".pi/agent/auth.json"),
            home.join(".pi/agent/auth.json"),
        )
        .unwrap();
        assert!(read_home_file(&home, ".pi/agent/auth.json").is_err());
        remove_home_file(&home, ".pi/agent/auth.json").unwrap();
        assert!(host.join(".pi/agent/auth.json").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_oversized_login_file_is_not_read() {
        let home = temp("oversized");
        std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
        std::fs::write(home.join(".pi/agent/auth.json"), vec![b' '; 65 * 1024]).unwrap();
        assert!(read_home_file(&home, ".pi/agent/auth.json").is_err());
        std::fs::write(home.join(".pi/agent/auth.json"), "{}").unwrap();
        assert_eq!(read_home_file(&home, ".pi/agent/auth.json").unwrap(), "{}");
        let _ = std::fs::remove_dir_all(home);
    }

    /// A Claude setup token reaches Pi in the environment with no file, and the
    /// host's stale `auth.json` must still go, or Pi would sign in as the host.
    #[test]
    fn a_token_only_credential_still_removes_the_host_login() {
        let home = std::env::temp_dir().join(format!("hulahoop-token-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
        std::fs::write(home.join(".pi/agent/auth.json"), "{\"anthropic\":{}}").unwrap();
        let mut env = Vec::new();
        apply_credential(
            &mut env,
            &json!({ "credential": { "env": [["ANTHROPIC_OAUTH_TOKEN", "sk-ant-oat"]], "files": [] }}),
            &home,
        )
        .unwrap();
        assert!(!home.join(".pi/agent/auth.json").exists());
        assert!(env.contains(&("ANTHROPIC_OAUTH_TOKEN".into(), "sk-ant-oat".into())));
        let _ = std::fs::remove_dir_all(home);
    }

    /// Only a login the harness changed is handed back, and a Claude Code file
    /// is handed back in Pi's entry format.
    #[test]
    fn a_refreshed_login_is_found_only_when_it_changed() {
        let home = std::env::temp_dir().join(format!("hulahoop-refresh-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&home).unwrap();
        let row = uuid::Uuid::now_v7();
        let written = json!({"openai-codex": {"type": "oauth", "access": "a1", "refresh": "r1", "expires": 1}});
        let spec = json!({ "credential": {
            "env": [],
            "files": [[".pi/agent/auth.json", written.to_string()]],
            "refresh": {"connector": "codex-sub", "row": row, "file": ".pi/agent/auth.json",
                        "key": "openai-codex", "format": "pi"},
        }});
        apply_credential(&mut Vec::new(), &spec, &home).unwrap();
        assert!(
            refreshed_login(&spec, &home).is_none(),
            "nothing changed yet"
        );

        let refreshed = json!({"openai-codex": {"type": "oauth", "access": "a2", "refresh": "r2", "expires": 2, "accountId": "acc"}});
        std::fs::write(home.join(".pi/agent/auth.json"), refreshed.to_string()).unwrap();
        let (refresh, entry) = refreshed_login(&spec, &home).expect("a changed login");
        assert_eq!(refresh.connector, "codex-sub");
        assert_eq!(refresh.row, row);
        assert_eq!(entry, refreshed["openai-codex"]);

        let claude = json!({ "credential": {
            "env": [],
            "files": [[".claude/.credentials.json", "{\"claudeAiOauth\":{\"accessToken\":\"a\",\"refreshToken\":\"r\",\"expiresAt\":1}}"]],
            "refresh": {"connector": "claude-sub", "row": row, "file": ".claude/.credentials.json",
                        "key": null, "format": "claude"},
        }});
        apply_credential(&mut Vec::new(), &claude, &home).unwrap();
        std::fs::write(
            home.join(".claude/.credentials.json"),
            "{\"claudeAiOauth\":{\"accessToken\":\"b\",\"refreshToken\":\"s\",\"expiresAt\":9}}",
        )
        .unwrap();
        let (_, entry) = refreshed_login(&claude, &home).expect("a changed Claude login");
        assert_eq!(
            entry,
            json!({"type": "oauth", "access": "b", "refresh": "s", "expires": 9})
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn stored_connector_replaces_host_login_and_passes_its_secret() {
        let home = std::env::temp_dir().join(format!("hulahoop-lumi-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
        std::fs::write(home.join(".pi/agent/auth.json"), "stale-host-login").unwrap();
        let mut env = Vec::new();
        apply_credential(
            &mut env,
            &json!({ "credential": {
                "env": [["ANTHROPIC_API_KEY", "connector-secret"]],
                "files": []
            }}),
            &home,
        )
        .unwrap();
        assert!(!home.join(".pi/agent/auth.json").exists());
        assert!(env.contains(&("ANTHROPIC_API_KEY".into(), "connector-secret".into())));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn next_question_uses_rotated_login() {
        let dir = std::env::temp_dir().join(format!("hulahoop-login-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source");
        let destination = dir.join("destination");
        std::fs::write(&source, "first").unwrap();
        refresh_login(&source, &destination, &dir);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&source, "rotated").unwrap();
        refresh_login(&source, &destination, &dir);
        assert_eq!(std::fs::read_to_string(destination).unwrap(), "rotated");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cli_refreshed_login_survives_older_host_file() {
        let dir = std::env::temp_dir().join(format!("hulahoop-login-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source");
        let destination = dir.join("destination");
        std::fs::write(&source, "expired").unwrap();
        refresh_login(&source, &destination, &dir);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&destination, "cli-rotated").unwrap();
        refresh_login(&source, &destination, &dir);
        assert_eq!(
            std::fs::read_to_string(&destination).unwrap(),
            "cli-rotated"
        );
        std::fs::remove_file(&source).unwrap();
        refresh_login(&source, &destination, &dir);
        assert!(!destination.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn login_refresh_rejects_symlinked_destination() {
        let dir = std::env::temp_dir().join(format!("hulahoop-login-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source");
        let target = dir.join("checkout-file");
        let destination = dir.join("destination");
        std::fs::write(&source, "host-secret").unwrap();
        std::fs::write(&target, "untouched").unwrap();
        std::os::unix::fs::symlink(&target, &destination).unwrap();
        refresh_login(&source, &destination, &dir);
        assert_eq!(std::fs::read_to_string(target).unwrap(), "untouched");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn diagnostics_expose_a_category_without_the_private_error() {
        let error = lumi_failure_category("Invalid API key: secret-value", "");
        assert!(error.contains("authentication"));
        assert!(!error.contains("secret-value"));
        assert!(lumi_failure_category("rate limit 429", "").contains("rate limit"));
    }
}

/// The fake adapter's script is named by a process-wide variable, so tests that
/// set it take turns.
#[cfg(test)]
static FAKE_SCRIPT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The process-wide variables a test points the runner at (the fake agent, a
/// PATH with stand-ins), set while this is held and put back as they were when
/// it is dropped, so no test leaves them behind for another.
#[cfg(test)]
struct TestEnv {
    _turn: tokio::sync::MutexGuard<'static, ()>,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

#[cfg(test)]
impl TestEnv {
    async fn new() -> TestEnv {
        TestEnv {
            _turn: FAKE_SCRIPT.lock().await,
            previous: Vec::new(),
        }
    }

    fn set(&mut self, name: &'static str, value: impl AsRef<std::ffi::OsStr>) {
        if !self.previous.iter().any(|(kept, _)| *kept == name) {
            self.previous.push((name, std::env::var_os(name)));
        }
        std::env::set_var(name, value);
    }
}

#[cfg(test)]
impl Drop for TestEnv {
    fn drop(&mut self) {
        for (name, value) in self.previous.drain(..).rev() {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

#[cfg(test)]
mod concurrent_runs_tests {
    use super::{checkout_lock, confinement, mirror_lock, run_command, Executor, LiveRun, TestEnv};
    use crate::client::{Client, Connection};
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    /// A server that answers each POST with what `answer` makes of it (no body
    /// for `null`) and keeps what it was sent.
    async fn fake_server(answer: impl Fn(&str) -> Value + Send + Sync + 'static) -> (String, Seen) {
        fake_server_with_status(move |path, _| (200, answer(path))).await
    }

    /// [`fake_server`] that also picks the status line, from the path and the
    /// body it was sent.
    async fn fake_server_with_status(
        answer: impl Fn(&str, &Value) -> (u16, Value) + Send + Sync + 'static,
    ) -> (String, Seen) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen: Seen = Arc::default();
        let kept = seen.clone();
        let answer = Arc::new(answer);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (kept, answer) = (kept.clone(), answer.clone());
                tokio::spawn(async move {
                    let mut buffer = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (head, body) = loop {
                        let size = socket.read(&mut chunk).await.unwrap_or(0);
                        if size == 0 {
                            return;
                        }
                        buffer.extend_from_slice(&chunk[..size]);
                        let text = String::from_utf8_lossy(&buffer).to_string();
                        let Some(end) = text.find("\r\n\r\n") else {
                            continue;
                        };
                        let length = text[..end]
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if buffer.len() >= end + 4 + length {
                            break (
                                text[..end].to_string(),
                                String::from_utf8_lossy(&buffer[end + 4..end + 4 + length])
                                    .to_string(),
                            );
                        }
                    };
                    let path = head
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or_default()
                        .to_string();
                    let parsed = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let (code, reply) = answer(&path, &parsed);
                    kept.lock().unwrap().push((path, parsed));
                    // Status 0: hang up without an answer, as a dead endpoint.
                    if code == 0 {
                        return;
                    }
                    let text = if reply.is_null() {
                        String::new()
                    } else {
                        reply.to_string()
                    };
                    let response = format!(
                        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        (base, seen)
    }

    /// A repo-less run of the fake adapter, as a claim hands it out.
    fn envelope(root: &Path, run_id: &str) -> Value {
        json!({
            "run": { "id": run_id },
            "spec": {
                "checkout": "none",
                "adapter": "fake",
                "model": "fake",
                "prompt": "",
                "run_id": run_id,
                "timeout_minutes": 1,
                "artifact_dir": root.join("runs").join(run_id),
                "input_path": root.join("input.json"),
            },
            "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
        })
    }

    /// A fresh, canonical directory for one test.
    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("hulahoop-{tag}-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        root.canonicalize().unwrap()
    }

    fn executable(path: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Hands out `envelopes` to claims, one each, then nothing; `heartbeat`
    /// is the answer to every heartbeat.
    async fn serve(envelopes: Vec<Value>, heartbeat: Value) -> (String, Seen) {
        let queue = Arc::new(Mutex::new(envelopes.into_iter()));
        fake_server(move |path| match path {
            "/internal/runs/claim" => queue.lock().unwrap().next().unwrap_or(Value::Null),
            "/internal/jobs/claim" => Value::Null,
            path if path.ends_with("/heartbeat") => heartbeat.clone(),
            _ => json!({}),
        })
        .await
    }

    async fn until_finished(live: &[LiveRun], seconds: u64) {
        for _ in 0..seconds * 10 {
            if live.iter().all(LiveRun::is_finished) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn posted_to(seen: &Seen, path: &str) -> Vec<Value> {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|(to, _)| to == path)
            .map(|(_, body)| body.clone())
            .collect()
    }

    /// What the fake server's `/mcp` answers to `tools/list`: the tools a run
    /// token is offered.
    fn mcp_tools(names: &[&str]) -> (u16, Value) {
        let tools: Vec<Value> = names.iter().map(|name| json!({ "name": name })).collect();
        (
            200,
            json!({ "jsonrpc": "2.0", "id": 1, "result": { "tools": tools } }),
        )
    }

    /// [`serve`] whose `/mcp` answers `mcp`.
    async fn serve_with_mcp(envelopes: Vec<Value>, mcp: (u16, Value)) -> (String, Seen) {
        let queue = Arc::new(Mutex::new(envelopes.into_iter()));
        fake_server_with_status(move |path, _| match path {
            "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
            "/internal/jobs/claim" => (200, Value::Null),
            "/mcp" => mcp.clone(),
            _ => (200, json!({})),
        })
        .await
    }

    const TOOLS_SKILL: &str =
        "---\nname: hulahoop\ndescription: test copy\n---\n\nEnd with `record_verdict`.\n";
    const RUN_TOKEN: &str = "hrt_0123456789abcdef_run_token";

    /// The agent finds the MCP endpoint at the runner's own server address,
    /// its run token beside it, and in its home the settings that name the
    /// endpoint and the skill the server sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_is_handed_the_mcp_endpoint_of_its_server() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("mcp-env");
        let run = uuid::Uuid::now_v7().to_string();
        // The run's artifact directory is writable inside the sandbox, so the
        // agent leaves what it found there.
        let seen_dir = root.join("runs").join(&run);
        let script = root.join("fake-agent.sh");
        executable(
            &script,
            &format!(
                "#!/bin/sh\nseen='{}'\n{}",
                seen_dir.display(),
                r#"tools="$HOME/.hulahoop-tools"
cp "$tools/mcp.json" "$seen/mcp.json"
cp "$tools/skills/hulahoop/SKILL.md" "$seen/SKILL.md"
cp "$tools/.claude-plugin/plugin.json" "$seen/plugin.json"
[ -e "$tools/.mcp.json" ] && touch "$seen/plugin-mcp"
printf '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"url=%s token=%s"}]}}\n' "$HULAHOOP_MCP_URL" "${HULAHOOP_MCP_TOKEN:+set}"
"#
            ),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let mut handed = envelope(&root, &run);
        handed["spec"]["mcp_token"] = json!(RUN_TOKEN);
        handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
        let (base, seen) =
            serve_with_mcp(vec![handed], mcp_tools(&["read_task", "record_verdict"])).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 30).await;

        let posts = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = posts.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{}", body["error"]);
        let text = body["body"].as_str().unwrap_or_default();
        assert!(text.contains(&format!("url={base}/mcp ")), "{text}");
        assert!(text.contains("token=set"), "{text}");

        // The runner asked the endpoint for its tools before the agent ran.
        let asked = posted_to(&seen, "/mcp");
        assert!(
            asked.iter().any(|body| body["method"] == "tools/list"),
            "{asked:?}"
        );
        // The settings: the address as written, the token only as a variable.
        let settings = std::fs::read_to_string(seen_dir.join("mcp.json"))
            .expect("the settings were in the run home while the agent ran");
        assert!(!settings.contains(RUN_TOKEN), "{settings}");
        let settings: Value = serde_json::from_str(&settings).unwrap();
        let entry = &settings["mcpServers"]["hulahoop"];
        assert_eq!(entry["url"], format!("{base}/mcp"));
        assert_eq!(
            entry["headers"]["Authorization"],
            "Bearer ${HULAHOOP_MCP_TOKEN}"
        );
        assert_eq!(
            std::fs::read_to_string(seen_dir.join("SKILL.md")).unwrap(),
            TOOLS_SKILL
        );
        let plugin: Value =
            serde_json::from_str(&std::fs::read_to_string(seen_dir.join("plugin.json")).unwrap())
                .unwrap();
        assert_eq!(plugin["name"], "hulahoop");
        assert!(!seen_dir.join("plugin-mcp").exists());
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// What one repo-less run with Hulahoop's tools left behind.
    struct ToolTurn {
        completion: Value,
        /// `HULAHOOP_TURN_PASS` of each time the agent was started, in order.
        passes: Vec<String>,
        prompts: Vec<Value>,
        /// Every line the agent printed to stdout.
        lines: Vec<String>,
        run: String,
    }

    /// Runs one repo-less fake turn handed Hulahoop's tools. The agent prints
    /// `pass=<HULAHOOP_TURN_PASS or first>` and then runs `script` (shell);
    /// `/mcp` answers its `n`th request with `mcp(n)`, the turn-result lookup
    /// its `n`th with `turn_result(n)`.
    async fn tool_turn(tag: &str, script: &str, mcp: Answer, turn_result: Answer) -> ToolTurn {
        harness_turn(tag, "fake", script, mcp, turn_result).await
    }

    /// [`tool_turn`] for `adapter`: for `pi` or `claude_code` the script is
    /// a stand-in for the harness's program, found first on PATH.
    async fn harness_turn(
        tag: &str,
        adapter: &str,
        script: &str,
        mcp: Answer,
        turn_result: Answer,
    ) -> ToolTurn {
        let mut test_env = TestEnv::new().await;
        let root = temp_root(tag);
        let text = format!("#!/bin/sh\necho \"pass=${{HULAHOOP_TURN_PASS:-first}}\"\n{script}\n");
        let run = uuid::Uuid::now_v7().to_string();
        let mut handed = envelope(&root, &run);
        if adapter == "fake" {
            let path = root.join("fake-agent.sh");
            executable(&path, &text);
            test_env.set("HULAHOOP_FAKE_SCRIPT", &path);
        } else {
            let bin = root.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let program = if adapter == "pi" { "pi" } else { "claude" };
            executable(&bin.join(program), &text);
            executable(
                &bin.join("direnv"),
                "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
            );
            let path = std::env::var("PATH").unwrap_or_default();
            test_env.set("PATH", format!("{}:{path}", bin.display()));
            handed["spec"]["adapter"] = json!(adapter);
            handed["spec"]["model"] = json!("");
        }
        handed["spec"]["sandbox"] = json!("off");
        handed["spec"]["mcp_token"] = json!(RUN_TOKEN);
        handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
        let queue = Arc::new(Mutex::new(vec![handed].into_iter()));
        let (lookups, calls) = (Arc::new(Mutex::new(0usize)), Arc::new(Mutex::new(0usize)));
        let (base, seen) = fake_server_with_status(move |path, _| match path {
            "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
            "/internal/jobs/claim" => (200, Value::Null),
            "/mcp" => mcp(next(&calls)),
            path if path.ends_with("/turn-result") => turn_result(next(&lookups)),
            _ => (200, json!({})),
        })
        .await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 60).await;
        let completion = posted_to(&seen, &format!("/internal/runs/{run}/complete"))
            .first()
            .expect("the run completed")
            .clone();
        let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
        let prompts = events
            .iter()
            .filter(|event| event["kind"] == "prompt")
            .cloned()
            .collect();
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
        let lines = events
            .iter()
            .filter(|event| event["kind"] == "stdout")
            .filter_map(|event| event["payload"]["line"].as_str())
            .map(|line| line.trim().to_string())
            .collect();
        ToolTurn {
            completion,
            passes: passes_of(&events),
            prompts,
            lines,
            run,
        }
    }

    /// A closing message as the fake adapter's JSON line.
    fn closing(text: &str) -> String {
        let message = json!({"type": "message_end", "message": {"role": "assistant",
            "content": [{"type": "text", "text": text}]}});
        format!("cat <<'EOF'\n{message}\nEOF")
    }

    fn tools_up() -> Answer {
        Arc::new(|_| mcp_tools(&["read_task", "record_verdict", "ask_question"]))
    }

    fn nothing_recorded() -> Answer {
        Arc::new(|_| {
            (
                200,
                json!({"verdict": null, "question": null, "commit_title": null}),
            )
        })
    }

    fn verdict_recorded() -> Answer {
        Arc::new(|_| {
            (
                200,
                json!({"verdict": "done", "question": null, "commit_title": null}),
            )
        })
    }

    /// A turn that exits cleanly without recording a verdict or a question is
    /// asked once more, in the same session, with a message that names the
    /// tools and no marker. Its closing message stays the first pass's; the
    /// completion says it was reminded and carries no verdict of its own.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_that_owes_its_result_is_reminded_once() {
        let handover = "The handover: what I did, and the checks I ran. ".repeat(4);
        let script = format!(
            "if [ \"$HULAHOOP_TURN_PASS\" = reminder ]; then\n{}\nelse\n{}\nfi",
            closing("Still nothing."),
            closing(&handover)
        );
        let turn = tool_turn("owes-result", &script, tools_up(), nothing_recorded()).await;
        let body = &turn.completion;
        assert_eq!(turn.passes, ["first", "reminder"], "{body}");
        assert_eq!(body["status"], "succeeded", "{}", body["error"]);
        assert_eq!(body["exit_code"], 0);
        assert_eq!(body["reminded"], true);
        assert!(
            body["verdict"].is_null() && body["question"].is_null(),
            "{body}"
        );
        assert_eq!(
            body["body"].as_str().unwrap_or_default().trim(),
            handover.trim()
        );

        assert_eq!(turn.prompts.len(), 2, "one prompt event per pass");
        let reminder = turn.prompts[1]["payload"]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(reminder.contains("record_verdict"), "{reminder}");
        assert!(reminder.contains("ask_question"), "{reminder}");
        for word in [
            "marker",
            "HULAHOOP_VERDICT",
            "HULAHOOP_QUESTION",
            "HULAHOOP_COMMIT",
            "HULAHOOP_MEMORY",
        ] {
            assert!(
                !reminder.contains(word),
                "the reminder names {word}: {reminder}"
            );
        }
    }

    /// A turn that recorded its verdict owes nothing: it is started once,
    /// and a closing message that names a verdict in the old form is only
    /// text, never a verdict on the completion.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_that_recorded_its_result_is_not_reminded() {
        let script = closing("Done.\n\nHULAHOOP_VERDICT: approved");
        let turn = tool_turn("recorded", &script, tools_up(), verdict_recorded()).await;
        let body = &turn.completion;
        assert_eq!(turn.passes, ["first"], "{body}");
        assert_eq!(body["status"], "succeeded", "{}", body["error"]);
        assert_eq!(body["reminded"], false);
        assert!(
            body["verdict"].is_null(),
            "nothing is read from prose: {body}"
        );
        assert!(body["question"].is_null(), "{body}");
    }

    /// A turn that failed is not asked to record anything: it is started once
    /// and fails as it did.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_turn_is_not_reminded() {
        let turn = tool_turn(
            "failed-turn",
            "echo 'it broke' >&2\nexit 3",
            tools_up(),
            nothing_recorded(),
        )
        .await;
        assert_eq!(turn.passes, ["first"], "{}", turn.completion);
        assert_eq!(turn.completion["status"], "failed");
        assert_ne!(turn.completion["reminded"], true);
    }

    /// Tools that answered when the run started but not when the turn owes
    /// its call fail the run as a failure of the host, with the unreachable
    /// reason, and the agent is not started again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tools_that_vanish_before_the_reminder_fail_the_run_as_unreachable() {
        let turn = tool_turn(
            "tools-vanish",
            &closing("The handover."),
            Arc::new(|call| {
                if call == 0 {
                    mcp_tools(&["record_verdict"])
                } else {
                    (503, json!({"error": "gone"}))
                }
            }),
            nothing_recorded(),
        )
        .await;
        let body = &turn.completion;
        assert_eq!(turn.passes, ["first"], "{body}");
        assert_eq!(body["status"], "failed", "{body}");
        let error = body["error"].as_str().unwrap_or_default();
        assert!(error.contains(crate::tools::UNREACHABLE), "{error}");
        assert!(error.contains("503"), "{error}");
    }

    /// A reminder pass that itself fails does not fail the run: the first
    /// pass's clean exit stands, and the server decides what the missing
    /// result means.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reminder_that_fails_does_not_fail_the_run() {
        let script = format!(
            "if [ \"$HULAHOOP_TURN_PASS\" = reminder ]; then\necho 'broke on the reminder' >&2\nexit 4\nfi\n{}",
            closing("The handover.")
        );
        let turn = tool_turn("reminder-fails", &script, tools_up(), nothing_recorded()).await;
        let body = &turn.completion;
        assert_eq!(turn.passes, ["first", "reminder"], "{body}");
        assert_eq!(body["status"], "succeeded", "{body}");
        assert_eq!(body["exit_code"], 0);
        assert!(body["error"].is_null(), "{body}");
        assert_eq!(body["reminded"], true);
        assert_eq!(
            body["body"].as_str().unwrap_or_default().trim(),
            "The handover."
        );
    }

    /// The arguments of each pass, from the `argv=` lines a stand-in printed.
    fn argvs(turn: &ToolTurn) -> Vec<Vec<String>> {
        turn.lines
            .iter()
            .filter_map(|line| line.strip_prefix("argv="))
            .map(|args| args.split_whitespace().map(str::to_string).collect())
            .collect()
    }

    /// The value after `flag` in `args`, if the flag is there.
    fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        let at = args.iter().position(|arg| arg == flag)?;
        args.get(at + 1).map(String::as_str)
    }

    /// The reminder goes to the same Claude Code session: the first pass pins
    /// the session to the run's id, the reminder resumes it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claude_code_turn_is_reminded_in_its_own_session() {
        let turn = harness_turn(
            "claude-session",
            "claude_code",
            "echo \"argv=$*\"",
            tools_up(),
            nothing_recorded(),
        )
        .await;
        assert_eq!(turn.passes, ["first", "reminder"], "{}", turn.completion);
        let argvs = argvs(&turn);
        assert_eq!(argvs.len(), 2, "{:?}", turn.lines);
        let session = flag_value(&argvs[0], "--session-id")
            .expect("the first pass pins its session")
            .to_string();
        assert_eq!(session, turn.run, "the run's id is the session's");
        assert_eq!(flag_value(&argvs[0], "--resume"), None);
        assert_eq!(flag_value(&argvs[1], "--resume"), Some(session.as_str()));
        assert_eq!(flag_value(&argvs[1], "--session-id"), None);
        assert_eq!(turn.completion["reminded"], true);
    }

    /// Pi keeps a session for a turn with tools: both passes name the same
    /// session id and directory, and neither runs without a session.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pi_turn_is_reminded_in_its_own_session() {
        let turn = harness_turn(
            "pi-session",
            "pi",
            "echo \"argv=$*\"",
            tools_up(),
            nothing_recorded(),
        )
        .await;
        assert_eq!(turn.passes, ["first", "reminder"], "{}", turn.completion);
        let argvs = argvs(&turn);
        assert_eq!(argvs.len(), 2, "{:?}", turn.lines);
        for args in &argvs {
            assert!(!args.iter().any(|arg| arg == "--no-session"), "{args:?}");
        }
        let session = flag_value(&argvs[0], "--session-id").expect("a pinned session");
        assert_eq!(flag_value(&argvs[1], "--session-id"), Some(session));
        let dir = flag_value(&argvs[0], "--session-dir").expect("a session directory");
        assert!(dir.ends_with(".pi/agent/sessions"), "{dir}");
        assert_eq!(flag_value(&argvs[1], "--session-dir"), Some(dir));
    }

    /// Asserts a run stopped before its agent: `sentinel` was never written,
    /// one completion says why, no prompt event was posted, the reason is on
    /// the run's events, and the run's home is gone.
    fn assert_stopped_before_the_agent(
        seen: &Seen,
        run: &str,
        sentinel: &Path,
        data_dir: &Path,
        reason: &str,
    ) {
        assert!(!sentinel.exists(), "the agent was started");
        let completed = posted_to(seen, &format!("/internal/runs/{run}/complete"));
        assert_eq!(completed.len(), 1, "exactly one completion: {completed:?}");
        let body = &completed[0];
        assert_eq!(body["status"], "failed", "{body}");
        let error = body["error"].as_str().unwrap_or_default();
        assert!(
            error.starts_with("the run could not reach Hulahoop's tools: "),
            "{error}"
        );
        assert!(
            error.contains(reason),
            "the reason {reason:?} is missing: {error}"
        );
        assert!(error.contains("hulahoop doctor"), "{error}");
        assert!(!body.to_string().contains(RUN_TOKEN), "{body}");
        let events = posted_to(seen, &format!("/internal/runs/{run}/events"));
        assert!(
            !events.iter().any(|event| event["kind"] == "prompt"),
            "no prompt was sent: {events:?}"
        );
        assert!(
            events.iter().any(|event| event["kind"] == "stderr"
                && event
                    .to_string()
                    .contains("could not reach Hulahoop's tools")),
            "the run's events say why: {events:?}"
        );
        assert!(
            !data_dir.join("home/runs").join(run).exists(),
            "the run home was removed"
        );
    }

    /// A run on a task with no repository whose tools cannot be reached is
    /// stopped before the agent starts, whichever way the endpoint fails.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_whose_tools_cannot_be_reached_never_starts_its_agent() {
        for (tag, mcp, reason) in [
            ("hung-up", (0, Value::Null), ""),
            ("unauthorized", (401, json!({ "error": "no" })), "401"),
            ("no-verdict", mcp_tools(&["read_task"]), "record_verdict"),
        ] {
            let mut test_env = TestEnv::new().await;
            let root = temp_root(&format!("mcp-{tag}"));
            let sentinel = root.join("agent-ran");
            let script = root.join("fake-agent.sh");
            executable(
                &script,
                &format!("#!/bin/sh\ntouch '{}'\necho 'Done.'\n", sentinel.display()),
            );
            test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
            let run = uuid::Uuid::now_v7().to_string();
            let mut handed = envelope(&root, &run);
            handed["spec"]["sandbox"] = json!("off");
            handed["spec"]["mcp_token"] = json!(RUN_TOKEN);
            handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
            let (base, seen) = serve_with_mcp(vec![handed], mcp).await;
            let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
            let executor = Executor::new(client, root.clone());
            let mut live: Vec<LiveRun> = Vec::new();
            assert!(executor.tick("runner", &mut live, 4).await.unwrap());
            until_finished(&live, 30).await;
            assert_stopped_before_the_agent(&seen, &run, &sentinel, &root, reason);
            drop(test_env);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    /// A Pi run the server handed no token cannot reach the tools either: it
    /// stops before `pi` is started. (The fake adapter without a token runs
    /// as before; every other fake run in this module is that case.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pi_run_without_a_token_never_starts_pi() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("mcp-no-token");
        let sentinel = root.join("agent-ran");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(
            &bin.join("pi"),
            &format!("#!/bin/sh\ntouch '{}'\n", sentinel.display()),
        );
        // The dev shell's PATH is this one, so `pi` is the stand-in above.
        executable(
            &bin.join("direnv"),
            "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
        );
        let path = std::env::var("PATH").unwrap_or_default();
        test_env.set("PATH", format!("{}:{path}", bin.display()));
        let run = uuid::Uuid::now_v7().to_string();
        let mut handed = envelope(&root, &run);
        handed["spec"]["sandbox"] = json!("off");
        handed["spec"]["adapter"] = json!("pi");
        handed["spec"]["model"] = json!("anthropic/x");
        handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
        let (base, seen) =
            serve_with_mcp(vec![handed], mcp_tools(&["read_task", "record_verdict"])).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 30).await;
        assert_stopped_before_the_agent(&seen, &run, &sentinel, &root, "no address or token");
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The run with a repository goes through the same check: with the
    /// endpoint refusing the token, its agent never starts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_in_a_checkout_whose_tools_cannot_be_reached_never_starts_its_agent() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("mcp-checkout");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(
            &bin.join("direnv"),
            "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
        );
        executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
        let path = std::env::var("PATH").unwrap_or_default();
        test_env.set("PATH", format!("{}:{path}", bin.display()));
        let sentinel = root.join("agent-ran");
        let script = root.join("fake-agent.sh");
        executable(
            &script,
            &format!("#!/bin/sh\ntouch '{}'\necho 'Done.'\n", sentinel.display()),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, "git", &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), "one\n").unwrap();
        std::fs::write(origin.join(".envrc"), "use flake\n").unwrap();
        std::fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
        sh(&origin, "git", &["add", "-A"]);
        sh(
            &origin,
            "git",
            &[
                "-c",
                "user.email=t@example.test",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "one",
            ],
        );

        let data = root.join("data");
        let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
        let run = uuid::Uuid::now_v7().to_string();
        let envelope = json!({
            "run": { "id": run },
            "spec": {
                "adapter": "fake",
                "model": "fake",
                "prompt": "",
                "run_id": run,
                "agent_name": "Developer",
                "timeout_minutes": 1,
                "sandbox": "off",
                "artifact_dir": data.join("runs").join(&run),
                "input_path": data.join("input.json"),
                "repo_path": mirror,
                "clone_url": origin,
                "checkout_project_id": uuid::Uuid::now_v7(),
                "issue_id": uuid::Uuid::now_v7(),
                "base_bookmark": "main",
                "attempt": 1,
                "issue": { "title": "Tidy" },
                "mcp_token": RUN_TOKEN,
                "tools_skill": TOOLS_SKILL,
            },
            "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
        });
        std::fs::create_dir_all(&data).unwrap();
        let (base, seen) = serve_with_mcp(vec![envelope], (401, json!({ "error": "no" }))).await;
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 60).await;
        assert_stopped_before_the_agent(&seen, &run, &sentinel, &data, "401");
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The runner trims a closing message before posting it: a multi-megabyte
    /// one goes out under the server's body limit, marked as trimmed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_multi_megabyte_closing_message_is_trimmed_before_it_is_posted() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("huge-closing");
        let script = root.join("fake-agent.sh");
        executable(
            &script,
            concat!(
                "#!/bin/sh\n",
                "printf '%s' '{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"'\n",
                "head -c 5000000 /dev/zero | tr '\\0' 'x'\n",
                "printf '%s\\n' '\\n\\nThe end of the handover.\"}]}}'\n",
            ),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let run = uuid::Uuid::now_v7().to_string();
        let (base, seen) = serve(vec![envelope(&root, &run)], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 30).await;

        let posts = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = posts.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{}", body["error"]);
        let text = body["body"].as_str().unwrap();
        assert!(
            text.len() <= hulahoop_core::COMPLETION_TEXT_LIMIT + 1024,
            "the closing message was trimmed to {} bytes",
            text.len()
        );
        assert!(text.contains("dropped"), "the trim says so");
        assert!(
            body["verdict"].is_null() && body["question"].is_null(),
            "a completion carries no verdict or question read from prose: {}",
            body
        );
        assert!(
            !text.contains("The end of the handover."),
            "the end of the text was cut"
        );
        assert!(body.to_string().len() < hulahoop_core::COMPLETION_BODY_LIMIT);
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A completion the server still refuses as too large is posted again in
    /// minimal form, which keeps whether the turn was reminded and says the
    /// rest was dropped. It carries no verdict: none is read from prose.
    #[tokio::test]
    async fn a_refused_completion_is_retried_minimal_with_its_reminder() {
        let (base, seen) = fake_server_with_status(|path, body| {
            if path.ends_with("/complete") && body["plan"].is_string() {
                (413, json!({}))
            } else {
                (200, json!({}))
            }
        })
        .await;
        let root = temp_root("refused");
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let full = json!({
            "status": "succeeded",
            "exit_code": 0,
            "error": Value::Null,
            "diff": "diff --git a/x b/x\n+x\n",
            "changed_paths": ["x"],
            "commit": "abc123",
            "reminded": true,
            "body": "The review.",
            "plan": "a plan",
            "artifact_limit_hit": false,
            "transcript": "lines",
        });
        executor.post_completion("run-1", full).await.unwrap();

        let posts = posted_to(&seen, "/internal/runs/run-1/complete");
        assert_eq!(posts.len(), 2, "refused once, then posted again");
        let minimal = &posts[1];
        assert_eq!(minimal["status"], "succeeded");
        assert_eq!(minimal["reminded"], true);
        assert!(minimal["verdict"].is_null(), "{minimal}");
        assert!(minimal["question"].is_null(), "{minimal}");
        assert_eq!(minimal["commit"], "abc123");
        assert_eq!(minimal["diff"], "");
        assert!(minimal["plan"].is_null());
        assert!(minimal["body"]
            .as_str()
            .unwrap()
            .starts_with("[the rest of this completion was dropped"));
        drop(root);
    }

    /// A minimal completion that is refused too is an error, not a success.
    #[tokio::test]
    async fn a_refused_minimal_completion_is_an_error() {
        let (base, seen) = fake_server_with_status(|_, _| (413, json!({}))).await;
        let root = temp_root("refused-twice");
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let result = executor
            .post_completion("run-3", json!({"status": "succeeded", "body": "x"}))
            .await;
        assert!(result.is_err());
        assert_eq!(posted_to(&seen, "/internal/runs/run-3/complete").len(), 2);
    }

    /// The retry is for a refusal only, and only once: any other failure is
    /// returned after a single post.
    #[tokio::test]
    async fn only_a_413_is_retried() {
        let (base, seen) = fake_server_with_status(|_, _| (500, json!({}))).await;
        let root = temp_root("not-413");
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let result = executor
            .post_completion("run-2", json!({"status": "succeeded", "body": "x"}))
            .await;
        assert!(result.is_err());
        assert_eq!(posted_to(&seen, "/internal/runs/run-2/complete").len(), 1);
    }

    /// Two runs claimed one after the other execute at the same time: each
    /// one's agent waits until the other's has started, and both finish and
    /// report what they used. Each has a home of its own while it runs, so
    /// one run's connector login never reaches the other, and the homes go
    /// with the runs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_runs_execute_side_by_side() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("side-by-side");
        let marks = root.join("started");
        let homes = root.join("homes");
        std::fs::create_dir_all(&marks).unwrap();
        std::fs::create_dir_all(&homes).unwrap();
        let script = root.join("fake-agent.sh");
        executable(
            &script,
            &format!(
                "#!/bin/sh\ntouch '{marks}'/\"$HULAHOOP_RUN_ID\"\necho \"$HOME\" > '{homes}'/\"$HULAHOOP_RUN_ID\"\nif grep -q connector-A \"$HOME/.pi/agent/auth.json\" 2>/dev/null; then echo yes; else echo no; fi > '{homes}'/\"$HULAHOOP_RUN_ID\".login\ni=0\nwhile [ \"$(ls '{marks}' | wc -l)\" -lt 2 ]; do\n  i=$((i+1)); [ $i -gt 200 ] && exit 7\n  sleep 0.1\ndone\necho 'both runs are going'\n",
                marks = marks.display(),
                homes = homes.display(),
            ),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

        let runs = [
            uuid::Uuid::now_v7().to_string(),
            uuid::Uuid::now_v7().to_string(),
        ];
        let mut first = envelope(&root, &runs[0]);
        // The two runs meet in a directory neither of them owns, which a sandbox
        // rightly does not allow; `a_sandboxed_turn_...` covers the sandbox.
        first["spec"]["sandbox"] = json!("off");
        let mut second = envelope(&root, &runs[1]);
        second["spec"]["sandbox"] = json!("off");
        first["spec"]["credential"] = json!({
            "env": [],
            "files": [[".pi/agent/auth.json", "{\"connector-A\":{\"type\":\"api_key\",\"key\":\"k\"}}"]],
        });
        let (base, seen) = serve(vec![first, second], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());

        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        assert_eq!(live.len(), 2, "the loop went on while the first run ran");
        until_finished(&live, 30).await;
        assert!(live.iter().all(LiveRun::is_finished));

        let claims = posted_to(&seen, "/internal/runs/claim");
        assert!(claims[0]["capacity"].is_object(), "{}", claims[0]);
        assert_eq!(claims[0]["capacity"]["running"], 0);
        assert_eq!(claims[1]["capacity"]["running"], 1);
        assert_eq!(claims[1]["capacity"]["maxRuns"], 4);
        assert!(claims[1]["capacity"]["pressure"].is_boolean());
        for run in &runs {
            let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
            let body = body.first().expect("the run completed");
            assert_eq!(body["status"], "succeeded", "{body}");
            assert!(body["peakMemoryBytes"].is_u64(), "{body}");
            assert!(body["diskGrowthBytes"].is_u64(), "{body}");
        }

        let home =
            |run: &str| PathBuf::from(std::fs::read_to_string(homes.join(run)).unwrap().trim());
        let login = |run: &str| {
            std::fs::read_to_string(homes.join(format!("{run}.login")))
                .unwrap()
                .trim()
                .to_string()
        };
        assert_ne!(home(&runs[0]), home(&runs[1]), "each run has its own home");
        for run in &runs {
            assert_eq!(home(run), root.join("home/runs").join(run));
            assert!(!home(run).exists(), "a run's home goes with the run");
        }
        assert_eq!(login(&runs[0]), "yes", "the connector run has its login");
        assert_eq!(login(&runs[1]), "no", "the other run never sees it");
        let cached =
            std::fs::read_to_string(root.join("home/fake/.pi/agent/auth.json")).unwrap_or_default();
        assert!(
            !cached.contains("connector-A"),
            "a connector login is never cached"
        );
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The runner records the task message it sends as a `prompt` run event,
    /// once, before anything the agent prints: the transcript shows it from
    /// there, whichever harness ran.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_task_message_is_posted_as_a_prompt_event_before_any_output() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("prompt-event");
        let script = root.join("fake-agent.sh");
        executable(&script, "#!/bin/sh\necho 'one line of output'\n");
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let run = uuid::Uuid::now_v7().to_string();
        let mut spec = envelope(&root, &run);
        spec["spec"]["sandbox"] = json!("off");
        let (base, seen) = serve(vec![spec], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 30).await;

        let completed = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = completed.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{}", body["error"]);

        let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
        let prompts: Vec<&Value> = events
            .iter()
            .filter(|event| event["kind"] == "prompt")
            .collect();
        assert_eq!(
            prompts.len(),
            1,
            "exactly one prompt event per run: {events:?}"
        );
        let text = prompts[0]["payload"]["text"]
            .as_str()
            .expect("the prompt event carries the message as text");
        assert!(text.starts_with("You are "), "{text}");
        let input = root.join("input.json");
        assert!(
            text.contains(&input.display().to_string()),
            "the message names the input file: {text}"
        );
        // The run's own `checkout` event may come first; the prompt precedes
        // everything the agent printed.
        let prompt_at = events.iter().position(|event| event["kind"] == "prompt");
        let output_at = events
            .iter()
            .position(|event| event["kind"] == "stdout" || event["kind"] == "stderr")
            .expect("the agent's line was forwarded");
        assert!(prompt_at < Some(output_at), "{events:?}");
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// With every slot taken the runner claims nothing, whatever the room:
    /// a server that ignored the room it was told would otherwise hand out
    /// more runs than the runner may hold. It still says how the host is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_runner_claims_nothing_and_reports_its_room() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("full");
        let release = root.join("release");
        let script = root.join("fake-agent.sh");
        executable(
            &script,
            &format!(
                "#!/bin/sh\ni=0\nwhile [ ! -e '{release}' ]; do\n  i=$((i+1)); [ $i -gt 300 ] && exit 7\n  sleep 0.1\ndone\n",
                release = release.display()
            ),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let run = uuid::Uuid::now_v7().to_string();
        let spare = uuid::Uuid::now_v7().to_string();
        let (base, seen) = serve(
            vec![envelope(&root, &run), envelope(&root, &spare)],
            json!({}),
        )
        .await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());

        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 1).await.unwrap());
        assert!(!executor.tick("runner", &mut live, 1).await.unwrap());
        assert_eq!(live.len(), 1);
        assert_eq!(posted_to(&seen, "/internal/runs/claim").len(), 1);
        let reports = posted_to(&seen, "/internal/runner/capacity");
        assert_eq!(reports.len(), 1, "the host is still reported");
        assert_eq!(reports[0]["capacity"]["running"], 1);
        assert_eq!(reports[0]["capacity"]["maxRuns"], 1);

        std::fs::write(&release, "").unwrap();
        until_finished(&live, 30).await;
        assert!(live.iter().all(LiveRun::is_finished));
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A run the disk guard picked is killed and, unlike one the server
    /// stopped, reports itself: failed, with the reason a person can act on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_stopped_for_disk_reports_why() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("disk-full");
        let script = root.join("fake-agent.sh");
        executable(&script, "#!/bin/sh\nsleep 60\necho 'never stopped'\n");
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let run = uuid::Uuid::now_v7().to_string();
        let (base, seen) = serve(vec![envelope(&root, &run)], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());

        let started = std::time::Instant::now();
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        live[0].watch.stop_for_disk();
        until_finished(&live, 30).await;
        assert!(live.iter().all(LiveRun::is_finished));
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the agent was stopped, not waited for"
        );
        let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        assert_eq!(completions.len(), 1, "the run reports how it ended");
        assert_eq!(completions[0]["status"], "failed", "{}", completions[0]);
        let error = completions[0]["error"].as_str().unwrap_or_default();
        assert!(error.starts_with("the disk is nearly full"), "got {error}");
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A run the server has cancelled (or declared dead) stops on the runner
    /// too: the heartbeat's reply says so, the agent's group is killed, and
    /// the run is not reported again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_the_server_stopped_stops_here_too() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("stopped");
        let script = root.join("fake-agent.sh");
        executable(&script, "#!/bin/sh\nsleep 60\necho 'never stopped'\n");
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let run = uuid::Uuid::now_v7().to_string();
        let (base, seen) = serve(
            vec![envelope(&root, &run)],
            json!({ "ok": true, "status": "cancelled" }),
        )
        .await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());

        let started = std::time::Instant::now();
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 30).await;
        assert!(live.iter().all(LiveRun::is_finished));
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the agent was stopped, not waited for"
        );
        assert!(
            posted_to(&seen, &format!("/internal/runs/{run}/complete")).is_empty(),
            "the server already ended the run"
        );
        assert!(!root.join("home/runs").join(&run).exists());
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A cleanup waits for a run still in the task's checkout, and deletes it
    /// once that run is done.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cleanup_waits_for_the_run_in_its_checkout() {
        let root = temp_root("cleanup-waits");
        let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let checkout = root
            .join("checkouts")
            .join(project.to_string())
            .join(issue.to_string());
        std::fs::create_dir_all(&checkout).unwrap();
        let (base, seen) = serve(Vec::new(), json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let job = uuid::Uuid::now_v7();
        let cleanup = json!({
            "job": { "id": job },
            "spec": {
                "kind": "cleanup",
                "repo_path": root.join("mirrors/none"),
                "payload": { "project_id": project, "issue_id": issue },
            },
        });

        let in_use = checkout_lock(&checkout);
        let run = in_use.lock().await;
        let waiting = tokio::spawn(async move { executor.run_job_apart(cleanup).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!waiting.is_finished(), "the cleanup waits for the run");
        assert!(checkout.exists());
        drop(run);
        tokio::time::timeout(Duration::from_secs(10), waiting)
            .await
            .expect("the cleanup goes once the run is done")
            .unwrap()
            .unwrap();
        assert!(!checkout.exists());
        assert_eq!(
            posted_to(&seen, &format!("/internal/jobs/{job}/complete")).len(),
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    fn sh(cwd: &Path, program: &str, args: &[&str]) -> String {
        let output = std::process::Command::new(program)
            .args(args)
            .current_dir(cwd)
            .env("JJ_USER", "t")
            .env("JJ_EMAIL", "t@example.test")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// Runs one turn in a real checkout whose agent changes a file and closes
    /// with `closing`; the server answers the run's turn-result lookup with
    /// `turn_result`. Returns the description of the commit the turn reported.
    async fn described_commit(tag: &str, closing: &str, turn_result: (u16, Value)) -> String {
        checkout_turn(tag, closing, Arc::new(move |_| turn_result.clone()), None)
            .await
            .description
    }

    /// The answer a fake endpoint gives to its `n`th request (from 0).
    type Answer = Arc<dyn Fn(usize) -> (u16, Value) + Send + Sync>;

    /// What one checkout turn left behind.
    struct CheckoutTurn {
        description: String,
        completion: Value,
        /// `HULAHOOP_TURN_PASS` of each time the agent was started, in order
        /// (`first` when it was unset).
        passes: Vec<String>,
        /// The `prompt` events the runner posted, one per pass.
        prompts: Vec<Value>,
    }

    /// The agent's passes, from the `pass=` lines it printed to stdout.
    fn passes_of(events: &[Value]) -> Vec<String> {
        events
            .iter()
            .filter(|event| event["kind"] == "stdout")
            .filter_map(|event| event["payload"]["line"].as_str())
            .filter_map(|line| line.trim().strip_prefix("pass="))
            .map(str::to_string)
            .collect()
    }

    /// [`described_commit`] with the turn-result answer picked per lookup,
    /// and, with `mcp`, Hulahoop's tools handed to the run: `/mcp` answers
    /// its `n`th request with `mcp(n)`.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn checkout_turn(
        tag: &str,
        closing: &str,
        turn_result: Answer,
        mcp: Option<Answer>,
    ) -> CheckoutTurn {
        let mut test_env = TestEnv::new().await;
        let root = temp_root(tag);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(
            &bin.join("direnv"),
            "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
        );
        executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
        let path = std::env::var("PATH").unwrap_or_default();
        test_env.set("PATH", format!("{}:{path}", bin.display()));
        let script = root.join("fake-agent.sh");
        let message = json!({"type": "message_end", "message": {"role": "assistant",
            "content": [{"type": "text", "text": closing}]}});
        executable(
            &script,
            &format!(
                "#!/bin/sh\necho \"pass=${{HULAHOOP_TURN_PASS:-first}}\"\necho two > a.txt\ncat <<'EOF'\n{message}\nEOF\n"
            ),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, "git", &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), "one\n").unwrap();
        std::fs::write(origin.join(".envrc"), "use flake\n").unwrap();
        std::fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
        sh(&origin, "git", &["add", "-A"]);
        sh(
            &origin,
            "git",
            &[
                "-c",
                "user.email=t@example.test",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "one",
            ],
        );

        let data = root.join("data");
        let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
        let run = uuid::Uuid::now_v7().to_string();
        let envelope = json!({
            "run": { "id": run },
            "spec": {
                "adapter": "fake",
                "model": "fake",
                "prompt": "",
                "run_id": run,
                "agent_name": "Developer",
                "timeout_minutes": 1,
                "artifact_dir": data.join("runs").join(&run),
                "input_path": data.join("input.json"),
                "repo_path": mirror,
                "clone_url": origin,
                "checkout_project_id": uuid::Uuid::now_v7(),
                "issue_id": uuid::Uuid::now_v7(),
                "base_bookmark": "main",
                "attempt": 1,
                "issue": { "title": "Tidy" },
            },
            "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
        });
        let mut envelope = envelope;
        if mcp.is_some() {
            envelope["spec"]["mcp_token"] = json!(RUN_TOKEN);
            envelope["spec"]["tools_skill"] = json!(TOOLS_SKILL);
        }
        let queue = Arc::new(Mutex::new(vec![envelope].into_iter()));
        let (lookups, calls) = (Arc::new(Mutex::new(0usize)), Arc::new(Mutex::new(0usize)));
        let (base, seen) = fake_server_with_status(move |path, _| match path {
            "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
            "/internal/jobs/claim" => (200, Value::Null),
            "/mcp" => match &mcp {
                Some(mcp) => mcp(next(&calls)),
                None => (404, json!({})),
            },
            path if path.ends_with("/turn-result") => turn_result(next(&lookups)),
            _ => (200, json!({})),
        })
        .await;
        std::fs::create_dir_all(&data).unwrap();
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 60).await;
        let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = body.first().expect("the run completed").clone();
        assert_eq!(body["status"], "succeeded", "{body}");
        let commit = body["commit"]
            .as_str()
            .expect("the turn committed")
            .to_string();
        let description = sh(
            &mirror,
            "jj",
            &[
                "--ignore-working-copy",
                "log",
                "--no-graph",
                "-r",
                &commit,
                "-T",
                "description",
            ],
        );
        let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
        let prompts = events
            .iter()
            .filter(|event| event["kind"] == "prompt")
            .cloned()
            .collect();
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
        CheckoutTurn {
            description,
            completion: body,
            passes: passes_of(&events),
            prompts,
        }
    }

    /// The current count, then one more.
    fn next(counter: &Mutex<usize>) -> usize {
        let mut count = counter.lock().unwrap();
        *count += 1;
        *count - 1
    }

    /// A commit title the agent named through MCP describes the turn's commit;
    /// a line in its closing message that looks like one is only text.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_commit_title_named_by_tool_describes_the_commit() {
        let described = described_commit(
            "commit-tool",
            "Changed it.\n\nHULAHOOP_COMMIT: Marker subject\nHULAHOOP_VERDICT: done",
            (
                200,
                json!({"verdict": null, "question": null, "commit_title": "Tool subject"}),
            ),
        )
        .await;
        assert_eq!(described, "Tool subject");
    }

    /// A failed lookup, or a run that named nothing, falls back to the task's
    /// title. Nothing is read out of the closing message, not even a line
    /// shaped like the old commit marker.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn without_a_named_title_the_task_title_describes_the_commit() {
        let failed = described_commit(
            "commit-fallback",
            "Changed it.\n\nHULAHOOP_COMMIT: Marker subject\nHULAHOOP_VERDICT: done",
            (500, json!({"error": "boom"})),
        )
        .await;
        assert_eq!(failed, "Tidy", "the closing message named no commit");
        let title = described_commit(
            "commit-title",
            "Changed it.\n\nHULAHOOP_COMMIT: Marker subject",
            (
                200,
                json!({"verdict": null, "question": null, "commit_title": null}),
            ),
        )
        .await;
        assert_eq!(title, "Tidy");
    }

    /// A checkout turn that changed files, recorded its verdict and named no
    /// commit owes the title: it is asked once more, in the same session. A
    /// title named then describes the commit; without one the task's title
    /// does, and the turn is not asked a third time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_that_changed_files_and_named_no_commit_is_reminded() {
        let tools: Answer = Arc::new(|_| mcp_tools(&["record_verdict", "name_commit"]));
        let named = checkout_turn(
            "commit-reminded",
            "Changed it.",
            Arc::new(|lookup| {
                let title = if lookup == 0 {
                    Value::Null
                } else {
                    json!("Named when asked")
                };
                (
                    200,
                    json!({"verdict": "done", "question": null, "commit_title": title}),
                )
            }),
            Some(tools.clone()),
        )
        .await;
        assert_eq!(named.passes, ["first", "reminder"], "{}", named.completion);
        assert_eq!(named.prompts.len(), 2, "one prompt event per pass");
        let reminder = named.prompts[1]["payload"]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(reminder.contains("name_commit"), "{reminder}");
        assert!(
            !reminder.contains("record_verdict"),
            "the verdict was recorded: {reminder}"
        );
        assert_eq!(named.completion["status"], "succeeded");
        assert_eq!(named.completion["reminded"], true);
        assert_eq!(named.description, "Named when asked");

        let unnamed = checkout_turn(
            "commit-still-unnamed",
            "Changed it.",
            Arc::new(|_| {
                (
                    200,
                    json!({"verdict": "done", "question": null, "commit_title": null}),
                )
            }),
            Some(tools),
        )
        .await;
        assert_eq!(
            unnamed.passes,
            ["first", "reminder"],
            "asked once, not twice"
        );
        assert_eq!(unnamed.completion["reminded"], true);
        assert_eq!(unnamed.description, "Tidy");
    }

    /// A checkout turn that recorded its verdict and named its commit owes
    /// nothing and is started once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_checkout_turn_that_owes_nothing_is_not_reminded() {
        let turn = checkout_turn(
            "commit-owes-nothing",
            "Changed it.",
            Arc::new(|_| {
                (
                    200,
                    json!({"verdict": "done", "question": null, "commit_title": "Tidy up"}),
                )
            }),
            Some(Arc::new(|_| mcp_tools(&["record_verdict", "name_commit"]))),
        )
        .await;
        assert_eq!(turn.passes, ["first"]);
        assert_eq!(turn.prompts.len(), 1);
        assert_eq!(turn.completion["reminded"], false);
        assert_eq!(turn.description, "Tidy up");
    }

    /// A turn tidies the mirror before it reports: the server starts the
    /// task's next turn the moment it hears, and that turn must not race the
    /// abandon of this one's empty commit. `direnv` and `just` are stand-ins
    /// here, so the turn needs no dev shell.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn a_turn_tidies_the_mirror_before_it_reports() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("tidy");
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(
            &bin.join("direnv"),
            "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
        );
        executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
        let path = std::env::var("PATH").unwrap_or_default();
        test_env.set("PATH", format!("{}:{path}", bin.display()));
        let script = root.join("fake-agent.sh");
        executable(&script, "#!/bin/sh\necho 'read it, changed nothing'\n");
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, "git", &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), "one\n").unwrap();
        std::fs::write(origin.join(".envrc"), "use flake\n").unwrap();
        std::fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
        sh(&origin, "git", &["add", "-A"]);
        sh(
            &origin,
            "git",
            &[
                "-c",
                "user.email=t@example.test",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "one",
            ],
        );

        let data = root.join("data");
        let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
        let run = uuid::Uuid::now_v7().to_string();
        let envelope = json!({
            "run": { "id": run },
            "spec": {
                "adapter": "fake",
                "model": "fake",
                "prompt": "",
                "run_id": run,
                "agent_name": "Developer",
                "timeout_minutes": 1,
                "artifact_dir": data.join("runs").join(&run),
                "input_path": data.join("input.json"),
                "repo_path": mirror,
                "clone_url": origin,
                "checkout_project_id": uuid::Uuid::now_v7(),
                "issue_id": uuid::Uuid::now_v7(),
                "base_bookmark": "main",
                "attempt": 1,
                "issue": { "title": "Tidy" },
            },
            "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
        });
        // What the mirror's last operation was when the run reported.
        let at_report: Arc<Mutex<Option<String>>> = Arc::default();
        let (kept, watched, queue) = (
            at_report.clone(),
            mirror.clone(),
            Arc::new(Mutex::new(vec![envelope].into_iter())),
        );
        let (base, seen) = fake_server(move |path| match path {
            "/internal/runs/claim" => queue.lock().unwrap().next().unwrap_or(Value::Null),
            "/internal/jobs/claim" => Value::Null,
            path if path.ends_with("/complete") => {
                let output = std::process::Command::new("jj")
                    .args([
                        "--ignore-working-copy",
                        "op",
                        "log",
                        "--no-graph",
                        "-n",
                        "1",
                        "-T",
                        "description",
                    ])
                    .current_dir(&watched)
                    .output()
                    .unwrap();
                *kept.lock().unwrap() = Some(String::from_utf8_lossy(&output.stdout).to_string());
                json!({})
            }
            _ => json!({}),
        })
        .await;
        std::fs::create_dir_all(&data).unwrap();
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());

        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 60).await;
        assert!(live.iter().all(LiveRun::is_finished));
        let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = body.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{body}");
        assert!(
            body["commit"].is_null(),
            "an untouched turn publishes nothing"
        );
        let last = at_report.lock().unwrap().clone().unwrap_or_default();
        assert!(
            last.starts_with("abandon commit"),
            "the empty commit went before the report, not after: {last:?}"
        );
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A turn in a real checkout runs inside the sandbox from setup to the
    /// formatter: it commits through jj, reports the sandbox it ran under, and
    /// neither the agent nor an agent-written `fmt` recipe can read the data
    /// directory.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sandboxed_turn_commits_and_cannot_read_the_data_dir() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("sandboxed-turn");
        let data = root.join("data");
        std::fs::create_dir_all(data.join("secrets")).unwrap();
        std::fs::write(data.join("connection.json"), "owner-token").unwrap();
        std::fs::write(data.join("secrets/vault.key"), "vault-key").unwrap();
        // The tools live beside the data directory, not above it: the sandbox shows
        // a program's directory, and that must not be the data's.
        let tools = root.join("tools");
        let bin = tools.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(
            &bin.join("direnv"),
            "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
        );
        executable(
            &bin.join("just"),
            &format!(
                "#!/bin/sh\ncase \"$1\" in\n  --summary) echo fmt ;;\n  fmt) cat '{}/connection.json' ;;\n  *) exit 0 ;;\nesac\n",
                data.display()
            ),
        );
        let path = std::env::var("PATH").unwrap_or_default();
        test_env.set("PATH", format!("{}:{path}", bin.display()));
        let script = tools.join("fake-agent.sh");
        let run = uuid::Uuid::now_v7().to_string();
        let artifacts = data.join("runs").join(&run);
        executable(
            &script,
            &format!(
                "#!/bin/sh\necho changed > a.txt\necho ran > '{a}/ran'\ncat '{d}/connection.json' > '{a}/leak-connection' 2>/dev/null\ncat '{d}/secrets/vault.key' > '{a}/leak-vault' 2>/dev/null\necho done\n",
                a = artifacts.display(),
                d = data.display()
            ),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, "git", &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), "one\n").unwrap();
        std::fs::write(origin.join(".envrc"), "use flake\n").unwrap();
        std::fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
        sh(&origin, "git", &["add", "-A"]);
        let identity = ["-c", "user.email=t@example.test", "-c", "user.name=t"];
        let mut commit = identity.to_vec();
        commit.extend(["commit", "-qm", "one"]);
        sh(&origin, "git", &commit);

        let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
        let envelope = json!({
            "run": { "id": run },
            "spec": {
                "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
                "agent_name": "Developer", "timeout_minutes": 1,
                "artifact_dir": artifacts, "input_path": data.join("input.json"),
                "repo_path": mirror, "clone_url": origin,
                "checkout_project_id": uuid::Uuid::now_v7(),
                "issue_id": uuid::Uuid::now_v7(),
                "base_bookmark": "main", "attempt": 1,
                "issue": { "title": "Change a" },
            },
            "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
        });
        let (base, seen) = serve(vec![envelope], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 60).await;
        assert!(live.iter().all(LiveRun::is_finished));

        let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = body.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{body}");
        assert!(
            body["commit"].is_string(),
            "the change was committed: {body}"
        );
        let sandbox = body["sandbox"].as_str().unwrap_or_default();
        assert!(
            sandbox.starts_with("bwrap:") || sandbox.starts_with("seatbelt:"),
            "{body}"
        );
        assert!(artifacts.join("ran").exists(), "the agent ran");
        for leak in ["leak-connection", "leak-vault"] {
            let read = std::fs::read_to_string(artifacts.join(leak)).unwrap_or_default();
            assert!(read.is_empty(), "{leak} read the data directory: {read:?}");
        }
        let fmt = std::fs::read_to_string(artifacts.join("just-fmt.log")).unwrap_or_default();
        assert!(
            !fmt.contains("owner-token"),
            "fmt read connection.json: {fmt}"
        );
        assert!(
            fmt.contains("[stderr]"),
            "fmt ran, and was refused: {fmt:?}"
        );
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A repo-less turn runs sandboxed and says which sandbox; with the switch
    /// off it runs without and says that instead.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_repo_less_turn_reports_its_sandbox_or_that_it_is_off() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("repo-less-sandbox");
        let tools = root.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        let script = tools.join("fake-agent.sh");
        executable(&script, "#!/bin/sh\necho 'answered'\n");
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let data = root.join("data");
        for (switch, expected) in [(None, "sandboxed"), (Some("off"), "off")] {
            let run = uuid::Uuid::now_v7().to_string();
            let mut given = envelope(&data, &run);
            if let Some(switch) = switch {
                given["spec"]["sandbox"] = json!(switch);
            }
            let (base, seen) = serve(vec![given], json!({})).await;
            let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
            let executor = Executor::new(client, data.clone());
            let mut live: Vec<LiveRun> = Vec::new();
            assert!(executor.tick("runner", &mut live, 4).await.unwrap());
            until_finished(&live, 30).await;
            let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
            let body = body.first().expect("the run completed");
            assert_eq!(body["status"], "succeeded", "{body}");
            let reported = body["sandbox"].as_str().unwrap_or_default();
            match expected {
                "off" => assert_eq!(reported, "off"),
                _ => assert!(
                    reported.starts_with("bwrap:") || reported.starts_with("seatbelt:"),
                    "{body}"
                ),
            }
        }
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Cancel and timeout stop the whole run: a process the agent started in a
    /// session of its own, inside the sandbox, goes when the agent's group does.
    /// Linux only: it finds the process through `/proc`, which macOS lacks.
    #[cfg(target_os = "linux")]
    #[test]
    fn stopping_a_sandboxed_agent_leaves_no_process_behind() {
        let root = temp_root("sandbox-kill");
        let (workdir, home, artifacts) = (root.join("work"), root.join("home"), root.join("art"));
        for dir in [&workdir, &home, &artifacts] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let paths = crate::sandbox::TurnPaths {
            workdir: &workdir,
            home: &home,
            artifact_dir: &artifacts,
            mirror: None,
            cache: None,
        };
        let profile = crate::sandbox::Profile::for_paths(&paths, &root).unwrap();
        let mut confine = crate::sandbox::Confinement::new(profile, &home, None);
        // `set -m` gives the background job a process group of its own.
        let invocation = crate::adapter::Invocation {
            program: confine.with_program("sh").unwrap(),
            args: vec!["-c".into(), "set -m; sleep 3141 & wait".into()],
            env: Vec::new(),
        };
        let env = confine.env();
        let mut child = crate::adapter::spawn(&invocation, &workdir, &env, Some(&confine)).unwrap();
        let sleeper = || -> Option<u32> {
            std::fs::read_dir("/proc")
                .ok()?
                .flatten()
                .find_map(|entry| {
                    let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
                    let cmdline = std::fs::read(entry.path().join("cmdline")).ok()?;
                    let mut words = cmdline.split(|byte| *byte == 0);
                    let program = words.next()?;
                    (program.ends_with(b"sleep") && words.next() == Some(b"3141")).then_some(pid)
                })
        };
        let started = std::time::Instant::now();
        let host_pid = loop {
            if let Some(pid) = sleeper() {
                break pid;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no sleeper");
            std::thread::sleep(Duration::from_millis(50));
        };
        super::kill_group(child.id() as i64);
        let _ = child.wait();
        let gone = std::time::Instant::now();
        while std::path::Path::new(&format!("/proc/{host_pid}")).exists() {
            assert!(gone.elapsed() < Duration::from_secs(10), "{host_pid} lives");
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// The real thing: a fresh jj workspace of this repository, and its whole
    /// suite run inside a turn's sandbox through the dev shell. Slow (it builds
    /// from nothing), so it is run by hand:
    /// `cargo test -p hulahoop-runner --lib -- --ignored a_real_just_test`.
    #[test]
    #[ignore = "builds and tests the whole repository inside the sandbox"]
    fn a_real_just_test_passes_inside_the_sandbox() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        // A workspace of the mirror keeps its store there: `.jj/repo` is a file
        // naming it, or the store itself in the primary workspace.
        let store = match std::fs::read_to_string(repo.join(".jj/repo")) {
            Ok(pointer) => repo
                .join(".jj")
                .join(pointer.trim())
                .canonicalize()
                .unwrap(),
            Err(_) => repo.join(".jj/repo"),
        };
        let mirror = store.parent().and_then(Path::parent).unwrap().to_path_buf();
        let root = temp_root("real-just-test");
        let data = root.join("data");
        let checkout = data.join("checkouts/real");
        std::fs::create_dir_all(data.join("checkouts")).unwrap();
        sh(
            &repo,
            "jj",
            &["workspace", "add", &checkout.to_string_lossy(), "-r", "@"],
        );
        let _forget = ForgetWorkspace {
            repo: &repo,
            name: "real",
        };
        let (home, artifacts) = (data.join("home/runs/real"), data.join("runs/real"));
        let cache = data.join("cache/real");
        for dir in [&home, &artifacts] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let paths = crate::sandbox::TurnPaths {
            workdir: &checkout,
            home: &home,
            artifact_dir: &artifacts,
            mirror: Some(&mirror),
            cache: Some(&cache),
        };
        let confine = confinement(&json!({}), &paths, &data)
            .unwrap()
            .expect("the sandbox is on");
        let outcome = run_command(
            &checkout,
            &["direnv", "exec", ".", "just", "test"],
            60,
            Some(&artifacts.join("just-test.log")),
            None,
            Some(&confine),
        )
        .unwrap();
        let log = std::fs::read_to_string(artifacts.join("just-test.log")).unwrap_or_default();
        let tail: Vec<&str> = log.lines().rev().take(15).collect();
        assert_eq!(outcome.exit_code, Some(0), "just test failed: {tail:#?}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A command that fills the stderr pipe before it writes to stdout used to
    /// block forever, because the two pipes were read one after the other.
    #[test]
    fn a_command_flooding_stderr_before_stdout_still_finishes() {
        let dir = temp_root("flood-stderr");
        let outcome = run_command(
            &dir,
            &[
                "sh",
                "-c",
                "head -c 300000 /dev/zero | tr '\\0' x >&2; echo done",
            ],
            1,
            Some(&dir.join("flood.log")),
            None,
            None,
        )
        .unwrap();
        assert_eq!(outcome.exit_code, Some(0));
        assert!(!outcome.timed_out);
        assert!(std::fs::read_to_string(dir.join("flood.log"))
            .unwrap()
            .contains("[stdout] done"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Forgets a jj workspace on drop, so a failed check leaves none behind.
    struct ForgetWorkspace<'a> {
        repo: &'a Path,
        name: &'a str,
    }

    impl Drop for ForgetWorkspace<'_> {
        fn drop(&mut self) {
            let _ = std::process::Command::new("jj")
                .current_dir(self.repo)
                .args(["workspace", "forget", self.name])
                .output();
        }
    }

    /// One lock per mirror, shared by every run and job: the same mirror gets
    /// the same lock, another mirror its own.
    #[tokio::test]
    async fn runs_on_one_mirror_take_turns_and_other_mirrors_do_not_wait() {
        let one = PathBuf::from("/data/mirrors/one");
        let other = PathBuf::from("/data/mirrors/other");
        assert!(Arc::ptr_eq(&mirror_lock(&one), &mirror_lock(&one)));
        assert!(!Arc::ptr_eq(&mirror_lock(&one), &mirror_lock(&other)));
        assert!(
            !Arc::ptr_eq(&checkout_lock(&one), &mirror_lock(&one)),
            "a checkout's lock is its own"
        );

        let held = mirror_lock(&one);
        let turn = held.lock().await;
        assert!(
            mirror_lock(&one).try_lock().is_err(),
            "the same mirror waits"
        );
        assert!(
            mirror_lock(&other).try_lock().is_ok(),
            "another mirror does not"
        );
        let waiting = tokio::spawn(async move {
            let lock = mirror_lock(&one);
            let _turn = lock.lock().await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished());
        drop(turn);
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("the next one gets its turn")
            .unwrap();
    }

    /// A git origin on `main` with the given files, committed once.
    fn origin_with(root: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let origin = root.join(name);
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, "git", &["init", "-q", "-b", "main"]);
        for (file, text) in files {
            std::fs::write(origin.join(file), text).unwrap();
        }
        sh(&origin, "git", &["add", "-A"]);
        sh(
            &origin,
            "git",
            &[
                "-c",
                "user.email=t@example.test",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "one",
            ],
        );
        origin
    }

    /// `direnv` and `just` stand-ins beside the data directory, on PATH.
    fn stand_in_tools(root: &Path, test_env: &mut TestEnv) -> PathBuf {
        let tools = root.join("tools");
        let bin = tools.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        executable(
            &bin.join("direnv"),
            "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
        );
        executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
        let path = std::env::var("PATH").unwrap_or_default();
        test_env.set("PATH", format!("{}:{path}", bin.display()));
        tools
    }

    /// A run of `own` in a project that also has `sibling`, both listed in
    /// `project_repos`, as a claim hands it out.
    fn two_repo_envelope(
        data: &Path,
        run: &str,
        own: (&uuid::Uuid, &Path),
        sibling: (&uuid::Uuid, &Path),
    ) -> Value {
        let artifacts = data.join("runs").join(run);
        let own_mirror = super::contract::mirror_dir(data, own.0);
        json!({
            "run": { "id": run },
            "spec": {
                "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
                "agent_name": "Developer", "timeout_minutes": 1,
                "artifact_dir": artifacts, "input_path": data.join("input.json"),
                "repo_path": own_mirror, "clone_url": own.1,
                "checkout_project_id": uuid::Uuid::now_v7(),
                "issue_id": uuid::Uuid::now_v7(),
                "base_bookmark": "main", "attempt": 1,
                "issue": { "title": "Change a" },
                "project_repos": [
                    {
                        "repo_id": own.0, "name": "api",
                        "repo_path": own_mirror, "clone_url": own.1,
                        "clone_token": null, "base_bookmark": "main", "own": true,
                    },
                    {
                        "repo_id": sibling.0, "name": "web",
                        "repo_path": super::contract::mirror_dir(data, sibling.0),
                        "clone_url": sibling.1,
                        "clone_token": null, "base_bookmark": "main", "own": false,
                    },
                ],
            },
            "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
        })
    }

    /// Done when 1: in a project with two repositories, a run working in one
    /// reads the other's files from its reference copy, and a write there is
    /// refused. The run itself still succeeds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_reads_its_siblings_reference_copy_and_cannot_write_it() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("sibling-reference");
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let tools = stand_in_tools(&root, &mut test_env);
        let (own_id, sibling_id) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let sibling_copy = super::contract::reference_dir(&data, &sibling_id);
        let run = uuid::Uuid::now_v7().to_string();
        let artifacts = data.join("runs").join(&run);
        let script = tools.join("fake-agent.sh");
        executable(
            &script,
            &format!(
                "#!/bin/sh\necho changed > a.txt\ncat '{s}/contract.txt' > '{a}/sibling' 2>/dev/null\necho x > '{s}/new.txt' 2>/dev/null\necho done\n",
                s = sibling_copy.display(),
                a = artifacts.display(),
            ),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let own = origin_with(
            &root,
            "own-origin",
            &[
                ("a.txt", "one\n"),
                (".envrc", "use flake\n"),
                (".gitignore", ".hulahoop/\n"),
            ],
        );
        let sibling = origin_with(
            &root,
            "sibling-origin",
            &[("contract.txt", "the web side\n")],
        );

        let envelope = two_repo_envelope(&data, &run, (&own_id, &own), (&sibling_id, &sibling));
        let (base, seen) = serve(vec![envelope], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 60).await;
        assert!(live.iter().all(LiveRun::is_finished));

        let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = body.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{body}");
        let sandbox = body["sandbox"].as_str().unwrap_or_default();
        assert!(
            sandbox.starts_with("bwrap:") || sandbox.starts_with("seatbelt:"),
            "{body}"
        );
        assert_eq!(
            std::fs::read_to_string(artifacts.join("sibling")).unwrap_or_default(),
            "the web side\n",
            "the agent could not read the sibling's reference copy"
        );
        assert!(
            !sibling_copy.join("new.txt").exists(),
            "the agent wrote into the sibling's reference copy"
        );
        // The own repository has a reference copy too, at its base.
        assert_eq!(
            std::fs::read_to_string(super::contract::reference_dir(&data, &own_id).join("a.txt"))
                .unwrap(),
            "one\n"
        );
        let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
        let references: Vec<&Value> = events
            .iter()
            .filter(|event| event["kind"] == "references")
            .collect();
        assert_eq!(references.len(), 1, "{events:?}");
        let ready = &references[0]["payload"]["ready"];
        assert_eq!(ready, &json!(["api", "web"]), "{events:?}");
        assert_eq!(references[0]["payload"]["failed"], json!([]));
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A sibling that cannot be prepared never fails the run: the run
    /// completes, and the `references` event names it under `failed`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sibling_that_cannot_be_prepared_does_not_fail_the_run() {
        let mut test_env = TestEnv::new().await;
        let root = temp_root("sibling-missing");
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let tools = stand_in_tools(&root, &mut test_env);
        let script = tools.join("fake-agent.sh");
        executable(&script, "#!/bin/sh\necho changed > a.txt\necho done\n");
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let (own_id, sibling_id) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let own = origin_with(
            &root,
            "own-origin",
            &[
                ("a.txt", "one\n"),
                (".envrc", "use flake\n"),
                (".gitignore", ".hulahoop/\n"),
            ],
        );
        let missing = root.join("no-such-origin");
        let run = uuid::Uuid::now_v7().to_string();

        let envelope = two_repo_envelope(&data, &run, (&own_id, &own), (&sibling_id, &missing));
        let (base, seen) = serve(vec![envelope], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 60).await;

        let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = body.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{body}");
        assert!(!super::contract::reference_dir(&data, &sibling_id).exists());
        let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
        let references: Vec<&Value> = events
            .iter()
            .filter(|event| event["kind"] == "references")
            .collect();
        assert_eq!(references.len(), 1, "{events:?}");
        let payload = &references[0]["payload"];
        assert_eq!(payload["ready"], json!(["api"]), "{payload}");
        let failed = payload["failed"].as_array().expect("failed is a list");
        assert_eq!(failed.len(), 1, "{payload}");
        assert_eq!(failed[0]["name"], "web");
        assert!(
            !failed[0]["error"].as_str().unwrap_or_default().is_empty(),
            "{payload}"
        );
        drop(test_env);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A `fetch` job of a repository in a multi-repository project makes its
    /// reference copy and reads the README's first line; once the project is
    /// down to one repository, the next fetch removes the copy.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_fetch_job_makes_or_removes_the_reference_copy_and_reads_the_readme() {
        let root = temp_root("fetch-reference");
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let origin = origin_with(
            &root,
            "origin",
            &[
                (
                    "README.md",
                    "[![CI](https://ci/b.svg)](https://ci)\n\n# Billing API\n\ntext\n",
                ),
                ("a.txt", "one\n"),
            ],
        );
        let repo = uuid::Uuid::now_v7();
        let copy = super::contract::reference_dir(&data, &repo);
        let (base, seen) = serve(Vec::new(), json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());
        let fetch = |job: uuid::Uuid, reference: bool| {
            json!({
                "job": { "id": job },
                "spec": {
                    "job_id": job,
                    "kind": "fetch",
                    "repo_id": repo,
                    "repo_path": super::contract::mirror_dir(&data, &repo),
                    "clone_url": origin,
                    "clone_token": null,
                    "base_bookmark": "main",
                    "base_revision": null,
                    "data_dir": data,
                    "reference": reference,
                    "payload": {},
                },
            })
        };

        let first = uuid::Uuid::now_v7();
        executor.run_job(fetch(first, true)).await.unwrap();
        let completed = posted_to(&seen, &format!("/internal/jobs/{first}/complete"));
        let body = completed.first().expect("the fetch completed");
        assert!(body["error"].is_null(), "{body}");
        assert_eq!(body["result"]["readme_line"], "Billing API", "{body}");
        assert_eq!(
            std::fs::read_to_string(copy.join("a.txt")).unwrap(),
            "one\n"
        );
        assert!(copy.join("README.md").exists());

        let second = uuid::Uuid::now_v7();
        executor.run_job(fetch(second, false)).await.unwrap();
        let completed = posted_to(&seen, &format!("/internal/jobs/{second}/complete"));
        let body = completed.first().expect("the second fetch completed");
        assert!(body["error"].is_null(), "{body}");
        assert!(
            !copy.exists(),
            "the reference copy outlived the second repository"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod hand_back_tests {
    use super::Executor;
    use crate::client::{Client, Connection};
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A server that answers every POST with `{}` and keeps what it was sent.
    async fn fake_server() -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let kept = kept.clone();
                tokio::spawn(async move {
                    let mut buffer = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (head, body) = loop {
                        let size = socket.read(&mut chunk).await.unwrap_or(0);
                        if size == 0 {
                            return;
                        }
                        buffer.extend_from_slice(&chunk[..size]);
                        let text = String::from_utf8_lossy(&buffer).to_string();
                        let Some(end) = text.find("\r\n\r\n") else {
                            continue;
                        };
                        let length = text[..end]
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if buffer.len() >= end + 4 + length {
                            break (
                                text[..end].to_string(),
                                String::from_utf8_lossy(&buffer[end + 4..end + 4 + length])
                                    .to_string(),
                            );
                        }
                    };
                    let path = head
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or_default()
                        .to_string();
                    kept.lock()
                        .unwrap()
                        .push((path, serde_json::from_str(&body).unwrap_or(Value::Null)));
                    let _ = socket
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                        .await;
                });
            }
        });
        (base, seen)
    }

    /// A Lumi answer whose harness refreshed its login hands the new entry
    /// back before the login file goes — on success and on failure alike — and
    /// its reply never carries the token it was given.
    #[tokio::test]
    async fn a_refreshed_lumi_login_is_handed_back_before_it_is_removed() {
        let mut test_env = super::TestEnv::new().await;
        let root = std::env::temp_dir().join(format!("hulahoop-handback-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let script = root.join("fake-harness.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
given=$(cat "$HOME/.pi/agent/auth.json")
printf '%s' '{"openai-codex":{"type":"oauth","access":"fresh-access","refresh":"fresh-refresh","expires":2}}' > "$HOME/.pi/agent/auth.json"
echo "reply: $given"
[ "$2" = fail ] && exit 3
exit 0
"#,
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let (base, seen) = fake_server().await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());

        let row = uuid::Uuid::now_v7();
        let given = json!({"openai-codex": {"type": "oauth", "access": "given-access-token-0123456789",
                                             "refresh": "given-refresh-token-0123456789", "expires": 1}});
        for model in ["ok", "fail"] {
            let job = uuid::Uuid::now_v7().to_string();
            let spec = json!({
                "artifact_dir": root.join(format!("work-{model}")),
                "payload": {"adapter": "fake", "model": model, "message": "hi", "system_prompt": ""},
                "credential": {
                    "env": [],
                    "files": [[".pi/agent/auth.json", given.to_string()]],
                    "refresh": {"connector": "codex-sub", "row": row, "file": ".pi/agent/auth.json",
                                "key": "openai-codex", "format": "pi"},
                },
            });
            let result = executor.job_lumi(&root, &spec, &job).await;
            let home = root.join("home/lumi").join(&job);
            assert!(
                !home.join(".pi/agent/auth.json").exists(),
                "the login file is gone after the answer"
            );
            let posted = seen.lock().unwrap().clone();
            let (path, body) = posted.last().expect("a hand-back").clone();
            assert_eq!(path, format!("/internal/jobs/{job}/credential"));
            assert_eq!(body["connector"], "codex-sub");
            assert_eq!(body["row"], json!(row));
            assert_eq!(body["entry"]["access"], "fresh-access");
            match model {
                "ok" => {
                    let reply = result.expect("an answer");
                    let text = reply.to_string();
                    assert!(!text.contains("given-access-token"), "{text}");
                }
                _ => assert!(result.is_err()),
            }
        }
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod write_skills_tests {
    use super::write_skills;

    /// The prompt names a skill by its path, so the file has to land exactly
    /// there: a slug rule that differs between server and runner sends the agent
    /// to a file that does not exist.
    #[test]
    fn a_skill_lands_where_the_prompt_says_it_does() {
        let dir = std::env::temp_dir().join(format!("hulahoop-skills-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).expect("checkout");
        let spec = serde_json::json!({ "skills": [
            { "name": "House Style", "description": "how we write", "body": "# House Style\nUse sentences." },
            { "name": "", "description": "no name", "body": "ignored" },
        ]});
        write_skills(&spec, &dir).expect("write skills");
        let path = dir.join(".hulahoop/skills/house-style/SKILL.md");
        assert_eq!(
            std::fs::read_to_string(&path).expect("skill file"),
            "# House Style\nUse sentences."
        );
        assert!(dir.join(".hulahoop/skills").read_dir().unwrap().count() == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_agent_with_no_skills_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("hulahoop-no-skills-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).expect("checkout");
        write_skills(&serde_json::json!({}), &dir).expect("no skills");
        assert!(!dir.join(".hulahoop").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod remote_tests {
    use super::github_remote;

    #[test]
    fn a_github_remote_names_its_owner_and_repository() {
        for remote in [
            "git@github.com:theskilllab/hulahoop.git",
            "https://github.com/theskilllab/hulahoop",
            "https://github.com/theskilllab/hulahoop.git",
            "ssh://git@github.com/theskilllab/hulahoop.git",
        ] {
            let (owner, name) = github_remote(remote).expect(remote);
            assert_eq!(owner, "theskilllab", "{remote}");
            assert_eq!(name, "hulahoop", "{remote}");
        }
    }

    #[test]
    fn a_remote_somewhere_else_is_refused_by_name() {
        let error = github_remote("https://gitlab.com/theskilllab/hulahoop.git")
            .expect_err("gitlab is not github");
        assert!(
            error.to_string().contains("somewhere else"),
            "unhelpful: {error}"
        );
    }
}

#[cfg(test)]
mod scratch_tests {
    use super::{is_repo_less, prepare_scratch, remove_scratch, write_skills};

    /// A repo-less run works in its own empty directory under the data dir,
    /// gets its skills written there like a checkout would, starts clean on a
    /// retry, and leaves nothing behind once it is removed.
    #[test]
    fn a_repo_less_run_gets_a_private_scratch_directory() {
        let data = std::env::temp_dir().join(format!("hulahoop-scratch-{}", uuid::Uuid::now_v7()));
        let run_id = uuid::Uuid::now_v7().to_string();
        let spec = serde_json::json!({
            "checkout": "none",
            "repo_path": null,
            "clone_url": null,
            "skills": [{ "name": "Report", "description": "how", "body": "# Report" }],
        });
        assert!(is_repo_less(&spec));
        assert!(!is_repo_less(&serde_json::json!({ "checkout": "repo" })));
        assert!(!is_repo_less(&serde_json::json!({})));

        let dir = prepare_scratch(&data, &run_id).expect("scratch");
        assert_eq!(dir, data.join("scratch").join(&run_id));
        assert_eq!(dir.read_dir().unwrap().count(), 0, "starts empty");
        write_skills(&spec, &dir).expect("skills");
        assert!(dir.join(".hulahoop/skills/report/SKILL.md").exists());
        std::fs::write(dir.join("left-over.txt"), "x").unwrap();

        let again = prepare_scratch(&data, &run_id).expect("scratch again");
        assert_eq!(again.read_dir().unwrap().count(), 0, "a retry starts clean");

        remove_scratch(&data, &run_id);
        assert!(!again.exists());
        assert!(prepare_scratch(&data, "../escape").is_err());
        let _ = std::fs::remove_dir_all(&data);
    }
}

#[cfg(test)]
mod checkout_tests {
    use super::{
        contract, host_repository, job_cleanup, job_forget_mirror, job_land, owned_checkout,
    };
    use std::path::Path;
    use std::process::Command;

    fn sh(cwd: &Path, program: &str, args: &[&str]) -> String {
        // CI machines have no jj identity, and jj will not push a commit without one.
        let output = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .env("JJ_USER", "t")
            .env("JJ_EMAIL", "t@example.test")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// A repository with no url has nothing to clone, and the run says so
    /// instead of working in some other directory.
    #[tokio::test]
    async fn a_repository_without_a_url_fails_clearly() {
        let mirror = std::env::temp_dir().join(format!("hulahoop-mirror-{}", uuid::Uuid::now_v7()));
        let spec = serde_json::json!({
            "repo_path": mirror,
            "clone_url": null,
        });
        let error = host_repository(&spec).await.unwrap_err().to_string();
        assert!(error.contains("no url to clone from"), "{error}");
        assert!(
            !mirror.exists(),
            "nothing is created for a repository without a url"
        );
    }

    /// The first use clones the url into the mirror through a temporary
    /// directory that does not outlive it.
    #[tokio::test]
    async fn a_mirror_is_cloned_into_place() {
        let root = std::env::temp_dir().join(format!("hulahoop-clone-{}", uuid::Uuid::now_v7()));
        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, "git", &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), "one\n").unwrap();
        sh(&origin, "git", &["add", "-A"]);
        sh(
            &origin,
            "git",
            &[
                "-c",
                "user.email=t@example.test",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "one",
            ],
        );
        let mirror = root.join("data/mirrors/repo");
        let spec = serde_json::json!({
            "repo_path": mirror,
            "clone_url": origin,
        });
        assert_eq!(host_repository(&spec).await.unwrap(), mirror);
        assert!(mirror.join(".jj").exists() && mirror.join("a.txt").exists());
        // The second use fetches the mirror it has.
        assert_eq!(host_repository(&spec).await.unwrap(), mirror);
        let left: Vec<_> = std::fs::read_dir(root.join("data/mirrors"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("repo")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A checkout is always `checkouts/<project id>/<task id>` under the data
    /// directory: ids that are not ids, and a symlink that leads out of it, are
    /// refused.
    #[test]
    fn a_checkout_is_derived_from_ids_and_stays_inside() {
        let data = std::env::temp_dir().join(format!("hulahoop-owned-{}", uuid::Uuid::now_v7()));
        let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let ids = |p: &str, i: &str| (serde_json::json!(p), serde_json::json!(i));

        let (p, i) = ids(&project.to_string(), &issue.to_string());
        let checkout = owned_checkout(&data, &p, &i).unwrap();
        assert_eq!(
            checkout,
            data.join("checkouts")
                .join(project.to_string())
                .join(issue.to_string())
        );
        for (p, i) in [
            ids("project", &issue.to_string()),
            ids("../../mirrors", &issue.to_string()),
            ids(&project.to_string(), ""),
        ] {
            assert!(owned_checkout(&data, &p, &i).is_err(), "{p} {i}");
        }

        // A project directory that is a symlink to the mirrors is not a checkout.
        let mirrors = data.join("mirrors");
        std::fs::create_dir_all(&mirrors).unwrap();
        std::fs::create_dir_all(data.join("checkouts")).unwrap();
        std::os::unix::fs::symlink(&mirrors, data.join("checkouts").join(project.to_string()))
            .unwrap();
        let (p, i) = ids(&project.to_string(), &issue.to_string());
        assert!(owned_checkout(&data, &p, &i).is_err());
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A cleanup deletes the task's checkout under the data directory and
    /// nothing else; a payload that names no task is refused.
    #[test]
    fn a_cleanup_only_deletes_task_checkouts() {
        let data = std::env::temp_dir().join(format!("hulahoop-cleanup-{}", uuid::Uuid::now_v7()));
        let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let checkout = data
            .join("checkouts")
            .join(project.to_string())
            .join(issue.to_string());
        let mirror = data.join("mirrors").join("repo");
        std::fs::create_dir_all(checkout.join("target")).unwrap();
        std::fs::create_dir_all(&mirror).unwrap();

        for payload in [
            serde_json::json!({ "checkout": mirror }),
            serde_json::json!({ "project_id": "..", "issue_id": issue }),
            serde_json::json!({ "project_id": project }),
        ] {
            let spec = serde_json::json!({
                "repo_path": data.join("mirrors/none"),
                "payload": payload,
            });
            assert!(job_cleanup(&data, &spec).is_err(), "{payload}");
        }
        assert!(mirror.exists() && checkout.exists());

        // The mirror is not a repository here, so only the directory goes.
        let spec = serde_json::json!({
            "repo_path": data.join("mirrors/none"),
            "payload": { "project_id": project, "issue_id": issue },
        });
        job_cleanup(&data, &spec).expect("cleanup");
        assert!(!checkout.exists());
        // Already gone is done, not an error.
        job_cleanup(&data, &spec).expect("cleanup again");
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A repository whose url changed loses its mirror and nothing else: the
    /// path has to be `mirrors/<repository id>`, whatever the server sent.
    #[tokio::test]
    async fn forgetting_a_mirror_only_deletes_that_mirror() {
        let data = std::env::temp_dir().join(format!("hulahoop-forget-{}", uuid::Uuid::now_v7()));
        let repo = uuid::Uuid::now_v7();
        let mirror = contract::mirror_dir(&data, &repo);
        let other = contract::mirror_dir(&data, &uuid::Uuid::now_v7());
        std::fs::create_dir_all(mirror.join(".jj")).unwrap();
        std::fs::create_dir_all(&other).unwrap();

        for spec in [
            serde_json::json!({ "repo_path": mirror }),
            serde_json::json!({ "repo_id": repo, "repo_path": other }),
            serde_json::json!({ "repo_id": repo, "repo_path": data }),
            serde_json::json!({ "repo_id": repo, "repo_path": other.join("..").join(repo.to_string()) }),
            serde_json::json!({ "repo_id": repo, "repo_path": format!("mirrors/{repo}") }),
        ] {
            assert!(job_forget_mirror(&data, &spec).await.is_err(), "{spec}");
        }
        assert!(mirror.exists() && other.exists());

        let spec = serde_json::json!({ "repo_id": repo, "repo_path": mirror });
        job_forget_mirror(&data, &spec).await.expect("forget");
        assert!(!mirror.exists() && other.exists());
        // Already gone is done, not an error.
        job_forget_mirror(&data, &spec).await.expect("forget again");
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A merge without a pull request moves the base forward to the merged
    /// head and pushes it, so the remote has the merge; a base that moved on
    /// sideways is refused instead of losing its work.
    #[test]
    fn a_landing_pushes_the_base_forward_only() {
        let root = std::env::temp_dir().join(format!("hulahoop-land-{}", uuid::Uuid::now_v7()));
        let origin = root.join("origin.git");
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, "git", &["init", "-q", "--bare", "-b", "main"]);
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        sh(&seed, "git", &["init", "-q", "-b", "main"]);
        std::fs::write(seed.join("a.txt"), "one\n").unwrap();
        sh(&seed, "git", &["add", "-A"]);
        let identity = ["-c", "user.email=t@example.test", "-c", "user.name=t"];
        sh(
            &seed,
            "git",
            &[&identity[..], &["commit", "-qm", "one"]].concat(),
        );
        sh(
            &seed,
            "git",
            &["push", "-q", &origin.to_string_lossy(), "main"],
        );

        let mirror = root.join("mirror");
        sh(
            &root,
            "jj",
            &[
                "git",
                "clone",
                "--colocate",
                "--",
                &origin.to_string_lossy(),
                "mirror",
            ],
        );
        // The task's head, on top of main.
        sh(&mirror, "jj", &["new", "main", "-m", "task"]);
        std::fs::write(mirror.join("b.txt"), "b\n").unwrap();
        let head = sh(
            &mirror,
            "jj",
            &["log", "-r", "@", "--no-graph", "-T", "commit_id"],
        );
        sh(&mirror, "jj", &["new"]);

        let spec = serde_json::json!({
            "base_bookmark": "main",
            "payload": { "revision": head },
        });
        let landed = job_land(&mirror, &spec).unwrap();
        assert_eq!(landed["base_revision"].as_str(), Some(head.as_str()));
        assert_eq!(sh(&origin, "git", &["rev-parse", "main"]), head);

        // main moves on elsewhere; an older sibling head cannot land on it.
        sh(&mirror, "jj", &["new", "main-", "-m", "other"]);
        std::fs::write(mirror.join("c.txt"), "c\n").unwrap();
        let sideways = sh(
            &mirror,
            "jj",
            &["log", "-r", "@", "--no-graph", "-T", "commit_id"],
        );
        let spec = serde_json::json!({
            "base_bookmark": "main",
            "payload": { "revision": sideways },
        });
        let error = job_land(&mirror, &spec).unwrap_err();
        assert!(
            format!("{error:#}").contains("could not move forward"),
            "{error:#}"
        );
        assert_eq!(sh(&origin, "git", &["rev-parse", "main"]), head);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod reclaim_tests {
    use super::*;

    fn checkout(data: &Path, task: &str, age_secs: u64) -> PathBuf {
        let root = data.join("checkouts/project").join(task);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join(".gitignore"), "/target/\n").unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("target/debug/app"), "x".repeat(8192)).unwrap();
        let init = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(init.status.success());
        idle_for(&root, age_secs);
        root
    }

    /// Makes a checkout look last worked in `age_secs` ago.
    fn idle_for(root: &Path, age_secs: u64) {
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age_secs);
        for entry in std::fs::read_dir(root).unwrap().flatten() {
            let _ = std::fs::File::open(entry.path()).and_then(|file| file.set_modified(at));
        }
        std::fs::File::open(root).unwrap().set_modified(at).unwrap();
    }

    fn data_dir(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("hh-idle-{name}-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::canonicalize(&root).unwrap()
    }

    #[test]
    fn idle_checkouts_give_up_their_build_outputs_and_keep_their_work() {
        let data = data_dir("give");
        let old = checkout(&data, "old", 7200);
        let older = checkout(&data, "older", 9000);
        std::fs::write(old.join("src/wip.rs"), "// not committed\n").unwrap();
        idle_for(&old, 7200);

        let reclaimed = reclaim_idle(&data, u64::MAX, RECLAIM_IDLE_FOR);

        assert_eq!(reclaimed.len(), 2);
        // Longest idle first.
        assert_eq!(reclaimed[0].checkout, older);
        for root in [&old, &older] {
            assert!(!root.join("target").exists());
            assert!(root.join("src/main.rs").exists());
        }
        assert!(old.join("src/wip.rs").exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn reclaiming_stops_once_enough_is_free() {
        let data = data_dir("enough");
        let old = checkout(&data, "old", 7200);
        let older = checkout(&data, "older", 9000);

        let reclaimed = reclaim_idle(&data, 1, RECLAIM_IDLE_FOR);

        assert_eq!(reclaimed.len(), 1);
        assert!(!older.join("target").exists());
        assert!(old.join("target").exists(), "the second was not needed");
        let _ = std::fs::remove_dir_all(&data);
    }

    const GIB: u64 = 1 << 30;

    #[test]
    fn the_disk_guard_does_nothing_while_the_reserve_is_intact() {
        assert_eq!(
            disk_guard(12 * GIB, 10 * GIB, &[GIB, 2 * GIB], false, false),
            DiskGuard::Fine
        );
        assert_eq!(
            disk_guard(10 * GIB, 10 * GIB, &[], false, true),
            DiskGuard::Fine
        );
    }

    #[test]
    fn inside_the_reserve_it_reclaims_before_it_stops_anything() {
        // Low, not yet critical.
        assert_eq!(
            disk_guard(7 * GIB, 10 * GIB, &[GIB, 6 * GIB], false, true),
            DiskGuard::Reclaim
        );
        // Critical, but reclaiming has not been tried yet.
        assert_eq!(
            disk_guard(2 * GIB, 10 * GIB, &[GIB, 6 * GIB], false, false),
            DiskGuard::Reclaim
        );
        // A reclaim is running: wait for what it frees.
        assert_eq!(
            disk_guard(GIB, 10 * GIB, &[GIB, 6 * GIB], true, true),
            DiskGuard::Wait
        );
    }

    #[test]
    fn critically_low_after_a_reclaim_it_stops_the_run_that_grew_most() {
        assert_eq!(
            disk_guard(2 * GIB, 10 * GIB, &[GIB, 6 * GIB, 3 * GIB], false, true),
            DiskGuard::Stop(1)
        );
        // A run already asked to stop reads as zero and is not picked again;
        // with nothing left to stop, reclaiming is all there is.
        assert_eq!(
            disk_guard(2 * GIB, 10 * GIB, &[0, 0], false, true),
            DiskGuard::Reclaim
        );
    }

    #[test]
    fn a_run_asked_to_stop_for_disk_is_not_one_the_server_stopped() {
        let watch = RunWatch::new(Meter::new(Need {
            memory_bytes: GIB,
            disk_bytes: GIB,
            cpu_cores: 1.0,
            max_cores: None,
            rank: crate::resources::Rank::UNRANKED,
        }));
        assert!(!watch.is_out_of_disk());
        watch.stop_for_disk();
        assert!(watch.is_out_of_disk());
        // It still has to report: only a run the server stopped stays silent.
        assert!(!watch.is_stopped());
        assert!(DISK_NEARLY_FULL.starts_with("the disk is nearly full"));
    }

    #[tokio::test]
    async fn a_checkout_in_use_or_just_worked_in_is_left_alone() {
        let data = data_dir("busy");
        let running = checkout(&data, "running", 7200);
        let recent = checkout(&data, "recent", 30);
        // A run holds its checkout for as long as it works in it.
        let lock = checkout_lock(&running);
        let _held = lock.lock().await;

        let reclaimed = reclaim_idle(&data, u64::MAX, RECLAIM_IDLE_FOR);

        assert_eq!(reclaimed, Vec::new());
        assert!(running.join("target/debug/app").exists());
        assert!(recent.join("target/debug/app").exists());
        let _ = std::fs::remove_dir_all(&data);
    }
}

#[cfg(test)]
mod handover_tests {
    //! Which message closes a turn. Nothing is read out of it: a turn's
    //! verdict, question, commit title and notes come only from its tool
    //! calls. The closing message is the longest one said after the last
    //! tool call that did work (calls that only record a result do not
    //! count), so a handover written before `record_verdict` and a short
    //! "Recorded." or stale monitor reply after it still close the turn.
    use super::Transcript;
    use serde_json::json;

    fn feed(transcript: &mut Transcript, value: serde_json::Value) {
        transcript.feed(&value.to_string());
    }

    fn say(transcript: &mut Transcript, text: &str) {
        feed(
            transcript,
            json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":text}]}}),
        );
    }

    fn result(transcript: &mut Transcript, text: &str) {
        feed(
            transcript,
            json!({"type":"result","subtype":"success","result":text}),
        );
    }

    /// One Claude Code tool call named `name`, and its answer.
    fn call(transcript: &mut Transcript, id: &str, name: &str) {
        feed(
            transcript,
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":id,"name":name,"input":{}}]}}),
        );
        feed(
            transcript,
            json!({"type":"user","message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":id,"content":"ok"}]}}),
        );
    }

    fn tool(transcript: &mut Transcript, id: &str) {
        call(transcript, id, "Bash");
    }

    fn handover() -> String {
        format!(
            "## Overview\n{}",
            "Did the work and ran the suite. ".repeat(100)
        )
    }

    /// HUL-8 attempt 14: tool calls, the handover, then two short replies to
    /// stale monitors. Claude Code also echoes each closing message in a
    /// `result` event.
    #[test]
    fn a_handover_survives_stale_monitor_replies() {
        let mut t = Transcript::default();
        say(&mut t, "Starting.");
        tool(&mut t, "t1");
        tool(&mut t, "t2");
        let report = handover();
        say(&mut t, &report);
        result(&mut t, &report);
        let stale1 = "That is the last stale monitor timing out.";
        say(&mut t, stale1);
        result(&mut t, stale1);
        let stale2 = "Another stale monitor; nothing changed.";
        say(&mut t, stale2);
        result(&mut t, stale2);
        assert_eq!(t.final_text(), report);
    }

    /// The handover, then the calls that record the turn's result, then a
    /// short acknowledgement: the handover closes the turn.
    #[test]
    fn a_handover_before_the_result_calls_closes_the_turn() {
        let mut t = Transcript::default();
        tool(&mut t, "t1");
        let report = handover();
        say(&mut t, &report);
        call(&mut t, "t2", "mcp__hulahoop__name_commit");
        call(&mut t, "t3", "mcp__hulahoop__save_note");
        call(&mut t, "t4", "mcp__hulahoop__record_verdict");
        say(&mut t, "Recorded.");
        result(&mut t, "Recorded.");
        assert_eq!(t.final_text(), report);
    }

    /// A question recorded through the tool after the explanation: the
    /// explanation is the closing message.
    #[test]
    fn an_explanation_before_an_asked_question_closes_the_turn() {
        let mut t = Transcript::default();
        tool(&mut t, "t1");
        let report = "Two stores would work; the choice changes the schema. ".repeat(5);
        say(&mut t, &report);
        call(&mut t, "t2", "mcp__hulahoop__ask_question");
        say(&mut t, "Asked.");
        assert_eq!(t.final_text(), report);
    }

    /// What was said before the last tool call that did work is not the
    /// closing message, however long.
    #[test]
    fn messages_before_the_last_work_call_are_not_the_closing_one() {
        let mut t = Transcript::default();
        tool(&mut t, "t1");
        say(
            &mut t,
            &"An early, long thought about the plan. ".repeat(20),
        );
        tool(&mut t, "t2");
        say(&mut t, "Real report.");
        assert_eq!(t.final_text(), "Real report.");
    }

    /// Of two messages after the last work call, the longer closes the turn;
    /// on a tie, the later.
    #[test]
    fn the_longest_message_after_the_work_closes_the_turn() {
        let mut t = Transcript::default();
        tool(&mut t, "t1");
        say(&mut t, "First words.");
        say(&mut t, "Last words!!");
        assert_eq!(t.final_text(), "Last words!!");
        let mut t = Transcript::default();
        tool(&mut t, "t1");
        say(&mut t, "A longer first message.");
        say(&mut t, "Short.");
        assert_eq!(t.final_text(), "A longer first message.");
    }

    /// A turn that made no tool call at all is closed by its longest message.
    #[test]
    fn without_any_tool_call_the_longest_message_closes_the_turn() {
        let mut t = Transcript::default();
        say(&mut t, "Hello.");
        say(&mut t, "The whole answer, in a few sentences.");
        say(&mut t, "Bye.");
        assert_eq!(t.final_text(), "The whole answer, in a few sentences.");
    }

    /// A harness that prints plain text is closed by its last line.
    #[test]
    fn plain_text_output_is_closed_by_its_last_line() {
        let mut t = Transcript::default();
        t.feed("working");
        t.feed("finished the work");
        assert_eq!(t.final_text(), "finished the work");
    }

    /// One Pi tool call named `name`, as its start and end events.
    fn pi_tool(transcript: &mut Transcript, id: &str, name: &str) {
        for kind in ["tool_execution_start", "tool_execution_end"] {
            feed(
                transcript,
                json!({"type":kind,"toolCallId":id,"toolName":name}),
            );
        }
    }

    /// Pi reports tool use as `tool_execution_*` events named by `toolName`,
    /// and replays the whole conversation in `agent_end`. Its result calls do
    /// not count as work either.
    #[test]
    fn pi_tool_events_mark_the_handover() {
        let mut t = Transcript::default();
        let text = |text: &str| json!({"role":"assistant","content":[{"type":"text","text":text}]});
        let early = text(&"Early and long. ".repeat(20));
        let report = text("Report: what changed and why.");
        let ack = text("Recorded.");
        feed(&mut t, json!({"type":"message_end","message":early}));
        pi_tool(&mut t, "c1", "bash");
        feed(&mut t, json!({"type":"message_end","message":report}));
        pi_tool(&mut t, "c2", "hulahoop_record_verdict");
        feed(&mut t, json!({"type":"message_end","message":ack}));
        feed(
            &mut t,
            json!({"type":"agent_end","messages":[early, report, ack]}),
        );
        assert_eq!(t.final_text(), "Report: what changed and why.");
    }

    /// A closing message that names a marker in a sentence is only text: it
    /// is shown whole and decides nothing.
    #[test]
    fn a_closing_message_that_names_a_marker_is_only_text() {
        let mut t = Transcript::default();
        tool(&mut t, "t1");
        let report =
            "I would normally write HULAHOOP_VERDICT: pass here.\n\nHULAHOOP_QUESTION: which one?";
        say(&mut t, report);
        assert_eq!(t.final_text(), report);
    }

    /// Claude Code writes one record per block and repeats snapshots; a
    /// repeated pre-tool message does not move into the closing messages.
    #[test]
    fn repeated_snapshots_do_not_cross_the_tool_boundary() {
        let mut t = Transcript::default();
        let early = "Early thoughts, at some length. ".repeat(10);
        say(&mut t, &early);
        tool(&mut t, "t1");
        say(&mut t, &early);
        say(&mut t, "Report.");
        assert_eq!(t.final_text(), "Report.");
    }
}

#[cfg(test)]
mod plan_file_tests {
    //! `plan.md` in the artifact directory is the turn's plan; the runner hands
    //! its text to the server in the completion.

    use super::read_plan;

    fn dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hulahoop-plan-file-{tag}-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_absent_plan_is_none() {
        let dir = dir("absent");
        assert_eq!(read_plan(&dir), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_empty_or_blank_plan_is_none() {
        let dir = dir("blank");
        std::fs::write(dir.join("plan.md"), "").unwrap();
        assert_eq!(read_plan(&dir), None);
        std::fs::write(dir.join("plan.md"), "  \n\t \n").unwrap();
        assert_eq!(read_plan(&dir), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_oversized_plan_is_none() {
        let dir = dir("big");
        std::fs::write(dir.join("plan.md"), "x".repeat(300 * 1024)).unwrap();
        assert_eq!(read_plan(&dir), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_plan_longer_than_a_summary_is_read_whole() {
        let dir = dir("whole");
        let plan = format!("# Plan\n\n{}", "Decision. ".repeat(3_000));
        std::fs::write(dir.join("plan.md"), &plan).unwrap();
        assert_eq!(read_plan(&dir), Some(plan));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod agent_github_token_tests {
    use super::{agent_env, seed_home_from};
    use serde_json::{json, Value};

    const JWT: &str = "eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiIxMjMifQ.c2lnbmF0dXJlc2lnbmF0dXJl";

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hulahoop-{name}-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn env_for(spec: &Value) -> Vec<(String, String)> {
        let root = temp("ghenv");
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let env = agent_env(spec, &root, &root, &home, None).unwrap();
        let _ = std::fs::remove_dir_all(root);
        env
    }

    fn get<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
        env.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn the_scoped_token_is_both_github_token_and_gh_token() {
        let env = env_for(&json!({ "agent_name": "dev", "github_token": "ghs_scoped" }));
        assert_eq!(get(&env, "GITHUB_TOKEN"), Some("ghs_scoped"));
        assert_eq!(get(&env, "GH_TOKEN"), Some("ghs_scoped"));
    }

    #[test]
    fn a_missing_or_empty_token_sets_neither_variable() {
        for spec in [
            json!({ "agent_name": "dev" }),
            json!({ "agent_name": "dev", "github_token": null }),
            json!({ "agent_name": "dev", "github_token": "" }),
        ] {
            let env = env_for(&spec);
            assert_eq!(get(&env, "GITHUB_TOKEN"), None);
            assert_eq!(get(&env, "GH_TOKEN"), None);
        }
    }

    /// A run is handed the MCP address and its run token, both or neither.
    #[test]
    fn the_mcp_url_and_run_token_are_both_set_or_neither() {
        let env = env_for(&json!({
            "agent_name": "dev",
            "mcp_url": "http://127.0.0.1:4000/mcp",
            "mcp_token": "hrt_run_token",
        }));
        assert_eq!(
            get(&env, "HULAHOOP_MCP_URL"),
            Some("http://127.0.0.1:4000/mcp")
        );
        assert_eq!(get(&env, "HULAHOOP_MCP_TOKEN"), Some("hrt_run_token"));
        for spec in [
            json!({ "agent_name": "dev" }),
            json!({ "agent_name": "dev", "mcp_url": "http://127.0.0.1:4000/mcp" }),
            json!({ "agent_name": "dev", "mcp_token": "hrt_run_token" }),
            json!({ "agent_name": "dev", "mcp_url": "", "mcp_token": "hrt_run_token" }),
            json!({ "agent_name": "dev", "mcp_url": "http://127.0.0.1:4000/mcp", "mcp_token": "" }),
        ] {
            let env = env_for(&spec);
            assert_eq!(get(&env, "HULAHOOP_MCP_URL"), None, "{spec}");
            assert_eq!(get(&env, "HULAHOOP_MCP_TOKEN"), None, "{spec}");
        }
    }

    #[test]
    fn the_app_jwt_of_a_job_payload_reaches_no_env_entry_or_scratch_file() {
        let spec = json!({
            "agent_name": "dev",
            "github_token": "ghs_scoped",
            "pull": { "app_token": JWT },
            "clone_token": "ghs_clone",
        });
        let env = env_for(&spec);
        assert!(env.iter().all(|(_, value)| !value.contains(JWT)));
        let home = temp("ghhome");
        seed_home_from(&home, None);
        fn walk(dir: &std::path::Path, found: &mut bool) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if std::fs::read_to_string(&path).is_ok_and(|text| text.contains(JWT)) {
                    *found = true;
                }
            }
        }
        let mut found = false;
        walk(&home, &mut found);
        assert!(!found);
        let _ = std::fs::remove_dir_all(home);
    }
}
