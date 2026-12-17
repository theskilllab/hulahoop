//! One tick of the loop: claim work, set up a checkout, run the agent, report.

use crate::adapter;
use crate::client::{Client, CompletionSent};
use crate::resources::{dir_size, LiveUse, Meter, Need};
use crate::sandbox::{self, Confinement, Mode, TurnPaths};
use crate::tools::{self, RunTools};
use crate::vcs::{output_within, Vcs, NETWORK_TIMEOUT};
use anyhow::{anyhow, bail, Context, Result};
use hulahoop_core::credential::{Refresh, CLAUDE_CREDENTIALS_FILE, PI_AUTH_FILE};
use hulahoop_core::redact::Redactor;
use hulahoop_core::{contract, github_api, slugify, Adapter, StopKind};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use turn::FirstWords;

mod capacity;
mod checkout;
mod commands;
mod confine;
mod first_commit;
mod github;
mod home;
mod jobs;
mod login_sync;
mod lumi;
mod lumi_tools;
mod memory_stop;
mod own_files;
mod process;
mod pull_text;
mod room;
mod transcript;
mod turn;

use crate::resources::{Host, Rank};
use crate::{resources, shares};
pub use capacity::*;
use checkout::*;
use confine::*;
use github::*;
pub use home::*;
use memory_stop::*;
use own_files::*;
use process::*;
#[cfg(test)]
use std::env;
#[cfg(test)]
use std::ffi::{OsStr, OsString};
use std::thread;
use tokio::runtime::Handle;
#[cfg(test)]
use tokio::sync::{Mutex, MutexGuard};
use tokio::task;
use tokio::task::JoinHandle;
use transcript::*;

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
    task: JoinHandle<()>,
    watch: Arc<RunWatch>,
}

impl LiveRun {
    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }
}

/// The ranks the server gave `live` runs when it claimed them, in the order
/// given.
fn ranks_of<'a>(live: impl Iterator<Item = &'a LiveRun>) -> Vec<Rank> {
    live.map(|run| run.watch.meter.need().rank).collect()
}

/// One live run as its work, its keepalive and the loop share it: what it
/// uses, the process group working for it now (the agent, the setup or
/// the format command), and whether the server has stopped it.
pub struct RunWatch {
    meter: Arc<Meter>,
    group: AtomicI64,
    stopped: AtomicBool,
    /// The runner chose this run to stop because the disk is nearly full.
    /// Unlike `stopped`, the server does not know yet: the run reports it.
    disk_full: AtomicBool,
    /// The runner chose this run to stop because the host is nearly out of
    /// memory: the kind the run reports, which tells the server whether to
    /// queue it again or hand it to a person, and the words for people.
    memory_stop: OnceLock<(StopKind, String)>,
    /// The last heartbeat said the run waits for build room.
    waiting: AtomicBool,
    /// The claim asked for the agent's first words and they are not sent yet.
    first_words: FirstWords,
}

impl RunWatch {
    fn new(meter: Arc<Meter>) -> Arc<RunWatch> {
        Arc::new(RunWatch {
            meter,
            group: AtomicI64::new(0),
            stopped: AtomicBool::new(false),
            disk_full: AtomicBool::new(false),
            memory_stop: OnceLock::new(),
            waiting: AtomicBool::new(false),
            first_words: FirstWords::default(),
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

    /// Asks the run to end because the host is nearly out of memory, with
    /// the `kind` and `message` it ends with. A paused run is let go first,
    /// or it would never hear it.
    fn stop_for_memory(&self, kind: StopKind, message: String) {
        let _ = self.memory_stop.set((kind, message));
        self.meter.resume();
    }

    fn is_out_of_memory(&self) -> bool {
        self.memory_stop.get().is_some()
    }

    /// Why the memory guard stopped the run, when it did.
    fn memory_stop(&self) -> Option<(StopKind, &str)> {
        self.memory_stop
            .get()
            .map(|(kind, message)| (*kind, message.as_str()))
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
        thread::spawn(move || kill_groups(&groups));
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

#[derive(Default)]
struct Outcome {
    exit_code: Option<i64>,
    timed_out: bool,
    final_text: String,
    /// Whether the turn was asked once more for the tool call it owed.
    reminded: bool,
    /// The harness ended by itself with an error: nothing of the runner's or
    /// the server's stopped it.
    quit: bool,
    /// Whether the turn was started once more after its harness quit.
    tried_again: bool,
    /// The harness quit with its own expired-session error.
    session_expired: bool,
    lines: Vec<String>,
    error: Option<String>,
    /// Why the run stopped, sent beside `error` as `stop_kind`.
    stop: Option<StopKind>,
    /// How long the agent waited for build room: not running time.
    waited: Duration,
}

impl Outcome {
    /// Ends the turn with `error`, for people, and `kind`, for the server.
    /// The only writer of `error`, so no failure goes out without a kind.
    fn stopped(&mut self, kind: StopKind, error: String) {
        self.stop = Some(kind);
        self.error = Some(error);
    }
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
    /// claims as before. With every slot taken it still claims with its
    /// room, which the server answers with no run but may answer with build
    /// room for a live one; without a room to send it claims nothing.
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
        let host = resources::probe_host(&self.data_dir);
        let capacity = host
            .as_ref()
            .map(|host| resources::capacity(host, &used, max_runs));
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
            let heavy = live.iter().filter(|run| !run.watch.meter.is_light());
            capacity["shareCores"] = json!(cores / (heavy.count() + 1) as f64);
            capacity["paused"] = json!(live
                .iter()
                .filter(|run| run.watch.meter.paused_for().is_some())
                .count());
            capacity
        });
        let full = live.len() >= max_runs;
        if full && capacity.is_none() {
            return Ok(false);
        }
        let Some(envelope) = self.client.claim_run(runner_id, capacity).await? else {
            return Ok(false);
        };
        if envelope["room"].is_object() {
            self.grant(live, &envelope["room"]);
            self.share(live, host.as_ref());
            return Ok(true);
        }
        if full {
            // The run is the runner's on the server already; dropping it would
            // leave it to the dead-run sweep.
            tracing::warn!("a full runner was handed a run; it starts all the same");
        }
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
        // A run spends long stretches in blocking calls (jj, the setup command,
        // the checkout walk), so it gets a thread of its own instead of a runtime
        // worker: several runs at once must not starve the loop or each
        // other's heartbeats.
        let task = task::spawn_blocking(move || {
            Handle::current().block_on(async move {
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
        // The run that has joined takes its share before it starts a build.
        self.share(live, host.as_ref());
        Ok(true)
    }

    /// Splits the host among the live runs, best ranked first: an even share
    /// of the cores each, the larger ones to the better ranked, and where runs have control groups, the memory limits
    /// that go with what the others hold and what the host has available
    /// now. Redone on every tick, so a run
    /// that ends gives its share back within a moment.
    fn share(&self, live: &[LiveRun], host: Option<&Host>) {
        let mut going: Vec<&LiveRun> = live.iter().filter(|run| !run.is_finished()).collect();
        let order = shares::rank_order(&ranks_of(going.iter().copied()));
        going = order.into_iter().map(|index| going[index]).collect();
        let limits: Vec<Option<usize>> = going
            .iter()
            .map(|run| run.watch.meter.max_cores())
            .collect();
        let light: Vec<bool> = going.iter().map(|run| run.watch.meter.is_light()).collect();
        let shares = shares::room_shares(host_cores(), &limits, &light);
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
        let reserve = resources::memory_reserve(host);
        let rss: Vec<u64> = going.iter().map(|run| run.watch.meter.rss()).collect();
        let total: u64 = rss.iter().sum();
        let soft =
            shares::has_swap().then(|| shares::soft_limit(host.memory_total, reserve, going.len()));
        for (run, rss) in going.iter().zip(&rss) {
            let hard = shares::hard_limit(
                host.memory_total,
                reserve,
                host.memory_available,
                run.watch.meter.held(),
                total - rss,
            );
            let meter = &run.watch.meter;
            let (hard, soft) = if meter.capped() {
                shares::light_limits(hard, meter.allowance())
            } else {
                (hard, soft)
            };
            meter.limit(hard, soft);
        }
    }

    /// Posts a run's completion, trimmed to the limits the server's route is
    /// built for. A completion still refused as too large is posted once more
    /// in minimal form, so the run's end is never lost to the size of the rest;
    /// one the server could not read is posted once more bare, so the run ends
    /// with its own reason and is not left for the heartbeat check.
    pub async fn post_completion(&self, run_id: &str, completion: Value) -> Result<()> {
        let trimmed = trim_completion(completion);
        let refusal = match self.client.complete_run(run_id, &trimmed).await? {
            CompletionSent::Sent => return Ok(()),
            CompletionSent::Refused(refusal) => refusal,
            CompletionSent::TooLarge => {
                tracing::warn!(
                    run_id,
                    "completion refused as too large, posting a minimal one"
                );
                match self
                    .client
                    .complete_run(run_id, &minimal_completion(&trimmed))
                    .await?
                {
                    CompletionSent::Sent => return Ok(()),
                    CompletionSent::Refused(refusal) => refusal,
                    CompletionSent::TooLarge => bail!(
                        "the server refused even the minimal completion of run {run_id} as too large"
                    ),
                }
            }
        };
        self.post_bare_completion(run_id, &trimmed, &refusal).await
    }

    /// Posts the bare form of a report the server could not read.
    async fn post_bare_completion(
        &self,
        run_id: &str,
        completion: &Value,
        refusal: &str,
    ) -> Result<()> {
        tracing::error!(
            run_id,
            refusal,
            "the server refused the run's report, posting a bare one"
        );
        match self
            .client
            .complete_run(run_id, &bare_report(completion, refusal))
            .await?
        {
            CompletionSent::Sent => Ok(()),
            CompletionSent::TooLarge => Err(anyhow!(
                "the server refused the report of run {run_id} ({refusal}) and its bare form as too large"
            )),
            CompletionSent::Refused(again) => Err(anyhow!(
                "the server refused the report of run {run_id} ({refusal}) and its bare form ({again})"
            )),
        }
    }
}

/// The fake adapter's script is named by a process-wide variable, so tests that
/// set it take turns.
#[cfg(test)]
static FAKE_SCRIPT: Mutex<()> = Mutex::const_new(());

/// The process-wide variables a test points the runner at (the fake agent, a
/// PATH with stand-ins), set while this is held and put back as they were when
/// it is dropped, so no test leaves them behind for another.
#[cfg(test)]
struct TestEnv {
    _turn: MutexGuard<'static, ()>,
    previous: Vec<(&'static str, Option<OsString>)>,
}

#[cfg(test)]
impl TestEnv {
    async fn new() -> TestEnv {
        TestEnv {
            _turn: FAKE_SCRIPT.lock().await,
            previous: Vec::new(),
        }
    }

    fn set(&mut self, name: &'static str, value: impl AsRef<OsStr>) {
        if !self.previous.iter().any(|(kept, _)| *kept == name) {
            self.previous.push((name, env::var_os(name)));
        }
        env::set_var(name, value);
    }
}

#[cfg(test)]
impl Drop for TestEnv {
    fn drop(&mut self) {
        for (name, value) in self.previous.drain(..).rev() {
            match value {
                Some(value) => env::set_var(name, value),
                None => env::remove_var(name),
            }
        }
    }
}

#[cfg(test)]
mod tests;
