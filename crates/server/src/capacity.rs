//! Runs share the host. Each run reports what it used, the next run's need is
//! predicted from that history, and a queued run starts only when the runner
//! says there is room for it. A run that does not fit waits with a reason a
//! person can read, and starts by itself once room frees up.

use crate::engine::Engine;
use crate::model::Run;
use crate::rank::{self, Rank, Standing};
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, NaiveDate, Utc};
use hulahoop_core::IssueStatus;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
/// What a run with too little history to go on is assumed to need: a build
/// and an agent harness, with room to spare rather than an optimistic guess.
const DEFAULT_MEMORY: u64 = 3 * GIB;
const DEFAULT_DISK: u64 = 4 * GIB;
const DEFAULT_CPU: f64 = 1.0;
/// A run with no repository works in an empty scratch directory.
const REPO_LESS_DISK: u64 = 512 * MIB;
/// A later turn reuses its task's checkout, so it only adds to it.
const LATER_TURN_DISK: u64 = GIB;
/// How many measured runs a prediction reads, newest first, and how few are
/// too few to mean anything.
const HISTORY: i64 = 20;
const MIN_HISTORY: usize = 3;
/// A run that has waited this long for room stops newer, smaller runs from
/// jumping ahead of it; otherwise a big run could wait forever.
const FAIRNESS_SECS: i64 = 10 * 60;
/// A run that has waited this long goes before every other, whatever their
/// rank, so low-ranked work is never starved.
const AGEING_SECS: i64 = 60 * 60;
/// A runner reports its capacity with every claim; an older report says
/// nothing about the host now.
const REPORT_FRESH_SECS: i64 = 30;

/// What a run is expected to take from the host while it runs.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Need {
    pub memory_bytes: u64,
    pub disk_bytes: u64,
    pub cpu_cores: f64,
    /// Which history the numbers came from, for logs and tests.
    #[serde(skip)]
    pub basis: &'static str,
    /// The least memory the run works with however few cores it has: the
    /// largest single process runs like it had.
    #[serde(skip)]
    pub floor_bytes: u64,
    /// How many cores the runs behind `memory_bytes` were allowed; none when
    /// they did not say.
    #[serde(skip)]
    pub measured_cores: Option<f64>,
    /// The most cores the run may have, when its memory at more would not
    /// fit the host. The runner keeps the run to it for as long as it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_cores: Option<u32>,
    /// Where the run ranked when it was claimed, for the runner to decide
    /// which run gives way when the host is short. None for a run claimed
    /// without ranking (an older runner).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<Rank>,
}

impl Need {
    /// The need of a run that may use `share` cores. Runs split the cores,
    /// and a build's memory follows the jobs it runs at once, so the memory
    /// measured at one share is scaled to the other: what lies above the
    /// floor grows and shrinks with the cores, the floor does not. A runner
    /// that does not split cores, or a history that did not say what it was
    /// measured with, leaves the need as it is.
    pub fn for_share(mut self, share: Option<f64>) -> Need {
        let (Some(share), Some(measured)) = (share, self.measured_cores) else {
            return self;
        };
        if measured < 1.0 || !share.is_finite() {
            return self;
        }
        let floor = self.floor_bytes.min(self.memory_bytes);
        let above = (self.memory_bytes - floor) as f64 * share.max(1.0) / measured;
        self.memory_bytes = floor.saturating_add(above as u64).max(1);
        self
    }

    /// The most whole cores, up to `widest`, at which the run's memory fits
    /// `room`. None when it does not fit even on one, or when the history
    /// does not say how its memory follows its cores.
    fn widest_fit(&self, room: u64, widest: u32) -> Option<u32> {
        self.measured_cores?;
        (1..=widest.max(1))
            .rev()
            .find(|cores| self.for_share(Some(f64::from(*cores))).memory_bytes <= room)
    }
}

/// The need of a run as this runner would start it now, and why it should
/// wait instead when it would start too narrow.
///
/// A build takes memory by the jobs it runs at once, and it runs one per core
/// it can see. So a run whose memory at its full share of the cores does not
/// fit is given fewer cores instead of being started to run the host out:
///
/// - Alone on the runner it may have as many cores as fit the room an idle
///   runner has, and at least one.
/// - Beside other runs it may have as many as fit the room left now. With
///   less than half its even share, it waits: two runs squeezed that far
///   finish later than one after the other.
///
/// A run narrowed by the room left now stays that narrow. One that fits its
/// share now may widen when the others end, up to what fits an idle runner.
pub fn fit(need: Need, capacity: &Capacity, live_on_runner: u32) -> (Need, Option<String>) {
    let Some(share) = capacity.share_cores.filter(|share| share.is_finite()) else {
        return (need, None);
    };
    if need.measured_cores.is_none() {
        return (need.for_share(Some(share)), None);
    }
    let (every, alone, even) = shares(&need, capacity, share, live_on_runner);
    let room = if live_on_runner == 0 {
        capacity.idle_memory_bytes.unwrap_or(capacity.memory_bytes)
    } else {
        capacity.memory_bytes
    };
    let now = need.widest_fit(room, even);
    let cores = now.unwrap_or(1);
    let mut fitted = need.for_share(Some(f64::from(cores)));
    // Narrowed by what is free now, it keeps that; otherwise the most an
    // idle runner has room for, which is no limit when that is every core.
    fitted.max_cores = if cores < even {
        Some(cores)
    } else {
        alone.filter(|alone| *alone < every)
    };
    let narrow = (live_on_runner > 0 && now.is_some() && cores * 2 < even).then(|| {
        format!(
            "Waiting for memory: room for {cores} of its {even} cores; {} left after the reserve and running builds",
            gb(capacity.memory_bytes)
        )
    });
    (fitted, narrow)
}

/// Every core of the runner, the most of them the run's memory fits on an
/// idle runner, and its even share of them beside the live runs.
fn shares(
    need: &Need,
    capacity: &Capacity,
    share: f64,
    live_on_runner: u32,
) -> (u32, Option<u32>, u32) {
    let every = (share * f64::from(live_on_runner + 1)).round().max(1.0) as u32;
    let alone = capacity
        .idle_memory_bytes
        .map(|room| need.widest_fit(room, every).unwrap_or(1));
    let even = (share.floor().max(1.0) as u32).min(alone.unwrap_or(u32::MAX));
    (every, alone, even)
}

/// What a waiting run is short of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortOf {
    Memory,
    Disk,
}

impl ShortOf {
    pub fn as_str(self) -> &'static str {
        match self {
            ShortOf::Memory => "memory",
            ShortOf::Disk => "disk",
        }
    }
}

/// How much more room the runner would have to have for `need` to start
/// beside its live runs: memory first, then disk. The memory is what the run
/// takes on the fewest cores [`fit`] would start it on, half its even share,
/// so the figure is the least that lets it go. None when it waits for
/// something else: a free slot, a host inside its reserve, another run.
pub fn short_of(need: Need, capacity: &Capacity, live_on_runner: u32) -> Option<(ShortOf, u64)> {
    if live_on_runner == 0 || capacity.full().is_some() || capacity.pressure {
        return None;
    }
    let least = match capacity.share_cores.filter(|share| share.is_finite()) {
        Some(share) if need.measured_cores.is_some() => {
            let (_, _, even) = shares(&need, capacity, share, live_on_runner);
            need.for_share(Some(f64::from(even.div_ceil(2))))
                .memory_bytes
        }
        share => need.for_share(share).memory_bytes,
    };
    if least > capacity.memory_bytes {
        return Some((ShortOf::Memory, least - capacity.memory_bytes));
    }
    (need.disk_bytes > capacity.disk_bytes)
        .then(|| (ShortOf::Disk, need.disk_bytes - capacity.disk_bytes))
}

/// The room a runner has for one more run, after its own reserve and what
/// its live runs are still expected to take.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capacity {
    pub memory_bytes: u64,
    pub disk_bytes: u64,
    pub cpu_cores: f64,
    /// The runner's cap on live runs (`HULAHOOP_MAX_RUNS`) and how many it has.
    #[serde(default)]
    pub max_runs: Option<u32>,
    #[serde(default)]
    pub running: Option<u32>,
    /// The host is inside its memory reserve: no new run may start, not even
    /// on an idle runner. Kept apart from `memory_bytes`, which also reads zero
    /// when the runner's live runs have merely reserved all the room.
    #[serde(default)]
    pub pressure: bool,
    /// The room the runner would have with none of its runs live. A run that
    /// needs more than this never fits beside others, so it does not hold the
    /// queue for them; it starts when the runner is idle.
    #[serde(default)]
    pub idle_memory_bytes: Option<u64>,
    #[serde(default)]
    pub idle_disk_bytes: Option<u64>,
    /// The cores one more run would get: the runner splits its cores evenly
    /// among its runs. None from a runner that does not split them.
    #[serde(default)]
    pub share_cores: Option<f64>,
    /// How many of the runner's runs are paused because the host is short
    /// of memory.
    #[serde(default)]
    pub paused: Option<u32>,
    /// What the host reports free, and the reserve the runner keeps back from
    /// it. `memory_bytes` and `disk_bytes` are what is left after the reserve
    /// and what the live runs are still expected to take; these say why they
    /// read as they do.
    #[serde(default)]
    pub host_memory_bytes: Option<u64>,
    #[serde(default)]
    pub host_disk_bytes: Option<u64>,
    #[serde(default)]
    pub memory_reserve_bytes: Option<u64>,
    #[serde(default)]
    pub disk_reserve_bytes: Option<u64>,
}

impl Capacity {
    fn full(&self) -> Option<(u32, u32)> {
        match (self.max_runs, self.running) {
            (Some(max), Some(running)) if running >= max => Some((running, max)),
            _ => None,
        }
    }

    /// Whether `need` fits the room the runner has when nothing of its own
    /// runs; a runner that does not say is taken to have it.
    fn fits_idle(&self, need: &Need) -> bool {
        self.idle_memory_bytes
            .is_none_or(|room| need.memory_bytes <= room)
            && self
                .idle_disk_bytes
                .is_none_or(|room| need.disk_bytes <= room)
    }
}

/// The last capacity a runner sent, and when.
#[derive(Debug, Clone)]
pub(crate) struct Report {
    capacity: Capacity,
    at: DateTime<Utc>,
    /// What the first run in the queue was short of when it was last tried.
    short: Option<Short>,
}

/// What keeps the first queued run from starting, with the sentence its
/// task shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Short {
    of: ShortOf,
    bytes: u64,
    reason: String,
}

/// What the Tasks page shows about the host: how many runs are going and
/// waiting, and the room the runner last reported.
#[derive(Debug, Clone, SimpleObject)]
pub struct RunnerCapacity {
    pub running: i64,
    pub waiting: i64,
    pub free_memory_bytes: i64,
    pub free_disk_bytes: i64,
    pub free_cpu_cores: f64,
    pub max_runs: Option<i64>,
    /// Runs whose builds are paused until the host has memory again.
    pub paused: i64,
    pub reported_at: DateTime<Utc>,
    /// How much more room the first run in the queue needs before it can
    /// start, and of what: `memory` or `disk`. None when nothing waits, or
    /// when it waits for something other than room.
    pub short_bytes: Option<i64>,
    pub short_of: Option<String>,
    /// The sentence that run's task shows.
    pub short_reason: Option<String>,
}

/// The value at the given percentile, by the nearest-rank method: the
/// smallest value at least `p` percent of the sample is at or below.
pub fn percentile<T: PartialOrd + Copy>(values: &[T], p: f64) -> Option<T> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    Some(sorted[rank.clamp(1, sorted.len()) - 1])
}

/// Bytes the way the board writes them: decimal gigabytes, one decimal.
fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Whether a run with this need may start now, and if not, why not in words
/// a person reads. A host inside its memory reserve takes nothing new. A
/// runner with nothing live takes the run whatever its need: that is how the
/// loop worked before runs shared the host, so a small host, a nearly full
/// disk, or a prediction bigger than the host's room still makes progress one
/// run at a time instead of never starting anything. Beside live runs,
/// memory, disk and CPU must all fit.
pub fn admit(need: &Need, capacity: &Capacity, live_on_runner: u32) -> Result<(), String> {
    if let Some((running, max)) = capacity.full() {
        return Err(slot_reason(running, max));
    }
    if capacity.pressure {
        return Err(PRESSURE.to_string());
    }
    if live_on_runner == 0 {
        return Ok(());
    }
    if need.memory_bytes > capacity.memory_bytes {
        return Err(short_reason(
            "memory",
            need.memory_bytes,
            capacity.memory_bytes,
            (capacity.memory_reserve_bytes, capacity.host_memory_bytes),
            "free memory",
        ));
    }
    if need.disk_bytes > capacity.disk_bytes {
        return Err(short_reason(
            "disk",
            need.disk_bytes,
            capacity.disk_bytes,
            (capacity.disk_reserve_bytes, capacity.host_disk_bytes),
            "free on disk",
        ));
    }
    // A runner that splits its cores has a share for every run it takes; one
    // more run only has to leave each a whole core.
    if let Some(share) = capacity.share_cores {
        return if share < 1.0 {
            Err("Waiting for CPU: every core already has a run".to_string())
        } else {
            Ok(())
        };
    }
    if need.cpu_cores > capacity.cpu_cores {
        return Err(format!(
            "Waiting for CPU: needs ~{:.1} cores, {:.1} free",
            need.cpu_cores,
            capacity.cpu_cores.max(0.0)
        ));
    }
    Ok(())
}

/// Why a run waits for `what`. `left` is the room after the reserve and the
/// live runs' expected growth, which is not what the host has free; a runner
/// that reports `(reserve, host free)` has both said, so a person can tell
/// them apart.
fn short_reason(
    what: &str,
    needs: u64,
    left: u64,
    (reserve, host_free): (Option<u64>, Option<u64>),
    free_label: &str,
) -> String {
    let Some((reserve, host_free)) = reserve.zip(host_free) else {
        return format!(
            "Waiting for {what}: needs ~{}, {} free",
            gb(needs),
            gb(left)
        );
    };
    format!(
        "Waiting for {what}: needs ~{}; {} left after the {} reserve and running builds ({} {free_label})",
        gb(needs),
        gb(left),
        gb(reserve),
        gb(host_free)
    )
}

/// The reason a queued run waits behind a higher-ranked one that has waited
/// past the fairness window.
fn behind_reason(top: &Standing) -> String {
    format!("behind {} ({})", top.key, top.status.title().to_lowercase())
}

/// The reason a To do run waits while the work of a started task waits.
fn further_along_reason(key: &str) -> String {
    format!("held: {key} is further along")
}

/// `reason`, with the run's place in the queue when it is not the first.
fn with_position(reason: &str, position: usize) -> String {
    if position > 1 {
        format!("{reason} (#{position} in the queue)")
    } else {
        reason.to_string()
    }
}

const HELD_FOR_TASK: &str = "Waiting for this task's other run to finish";
const PRESSURE: &str = "Waiting for memory: the host is short of memory";

fn slot_reason(running: u32, max: u32) -> String {
    format!("Waiting for a free slot: {running} of {max} runs are going")
}

/// What a run is assumed to need when its history cannot be read.
fn default_need(repo_less: bool, later_turn: bool) -> Need {
    Need {
        memory_bytes: DEFAULT_MEMORY,
        disk_bytes: if repo_less {
            REPO_LESS_DISK
        } else if later_turn {
            LATER_TURN_DISK
        } else {
            DEFAULT_DISK
        },
        cpu_cores: DEFAULT_CPU,
        basis: "defaults",
        floor_bytes: 0,
        measured_cores: None,
        max_cores: None,
        rank: None,
    }
}

/// One measured run: peak memory, average cores, checkout growth, its
/// largest process and the cores it was allowed.
type Measure = (i64, f64, i64, Option<i64>, Option<f64>);

impl Engine {
    /// Measured runs, newest first: on `repo` (none means repo-less runs),
    /// by `agent` when one is named. `later_turns_only` keeps the runs that
    /// were not their task's first, whose checkout already existed.
    async fn measured_history(
        &self,
        repo: Option<Uuid>,
        agent: Option<Uuid>,
        later_turns_only: bool,
    ) -> Result<Vec<Measure>> {
        let mut sql = String::from(
            "select r.peak_memory_bytes, r.cpu_cores, r.disk_growth_bytes,
                    r.peak_process_bytes, r.cores_allowed from runs r
              where r.peak_memory_bytes is not null and r.cpu_cores is not null
                and r.disk_growth_bytes is not null and r.finished_at is not null
                and r.resource_scope = 'tree'",
        );
        sql.push_str(if repo.is_some() {
            " and r.repo_id = ?"
        } else {
            " and r.repo_id is null"
        });
        if agent.is_some() {
            sql.push_str(" and r.agent_id = ?");
        }
        if later_turns_only {
            sql.push_str(
                " and exists (select 1 from runs p where p.issue_id = r.issue_id and p.created_at < r.created_at)",
            );
        }
        sql.push_str(" order by r.finished_at desc limit ?");
        let mut query = sqlx::query_as::<_, Measure>(&sql);
        if let Some(repo) = repo {
            query = query.bind(repo);
        }
        if let Some(agent) = agent {
            query = query.bind(agent);
        }
        Ok(query.bind(HISTORY).fetch_all(&self.db.pool).await?)
    }

    /// The first history in `tiers` with enough runs to go on, and its name.
    async fn history_from(
        &self,
        tiers: &[(Option<Uuid>, Option<Uuid>, &'static str)],
        later_turns_only: bool,
    ) -> Result<Option<(Vec<Measure>, &'static str)>> {
        for (repo, agent, basis) in tiers {
            let history = self
                .measured_history(*repo, *agent, later_turns_only)
                .await?;
            if history.len() >= MIN_HISTORY {
                return Ok(Some((history, basis)));
            }
        }
        Ok(None)
    }

    /// Whether the run's task already has its checkout: an earlier run of the
    /// task made it, a task that is not done or cancelled still keeps it, and
    /// no cleanup was queued for it since (a task that moved to another
    /// repository loses its checkout while it stays open).
    async fn checkout_exists(&self, run: &Run) -> Result<bool> {
        if run.repo_id.is_none() {
            return Ok(false);
        }
        let (latest,): (Option<String>,) = sqlx::query_as(
            "select max(created_at) from runs where issue_id = ? and id != ?
                and created_at <= (select created_at from runs where id = ?)",
        )
        .bind(run.issue_id)
        .bind(run.id)
        .bind(run.id)
        .fetch_one(&self.db.pool)
        .await?;
        let Some(latest) = latest else {
            return Ok(false);
        };
        let (cleaned,): (i64,) = sqlx::query_as(
            "select count(*) from runner_jobs where kind = 'cleanup' and issue_id = ? and created_at > ?",
        )
        .bind(run.issue_id)
        .bind(latest)
        .fetch_one(&self.db.pool)
        .await?;
        if cleaned > 0 {
            return Ok(false);
        }
        let issue = self.issue(run.issue_id).await?;
        Ok(!issue.status_enum().is_terminal())
    }

    /// What a run is expected to need: the 90th percentile of what runs like
    /// it used. Like it means the same repository and agent; with fewer than
    /// three of those, the same repository; with fewer still, the defaults.
    pub async fn predict_need(&self, run: &Run) -> Result<Need> {
        let later_turn = self.checkout_exists(run).await?;
        self.predict_for(run.repo_id, run.agent_id, later_turn)
            .await
    }

    /// [`Engine::predict_need`] for a run on `repo` by `agent`; `later_turn`
    /// says the task's checkout already exists.
    async fn predict_for(&self, repo: Option<Uuid>, agent: Uuid, later_turn: bool) -> Result<Need> {
        let tiers: Vec<(Option<Uuid>, Option<Uuid>, &'static str)> = match repo {
            Some(repo) => vec![
                (Some(repo), Some(agent), "repository and agent"),
                (Some(repo), None, "repository"),
            ],
            None => vec![(None, Some(agent), "agent")],
        };
        let found = self.history_from(&tiers, false).await?;
        let (history, basis) = match &found {
            Some((history, basis)) => (history.as_slice(), *basis),
            None => (&[][..], "defaults"),
        };
        let memory: Vec<u64> = history.iter().map(|m| m.0.max(0) as u64).collect();
        let cpu: Vec<f64> = history.iter().map(|m| m.1.max(0.0)).collect();
        let disk: Vec<u64> = history.iter().map(|m| m.2.max(0) as u64).collect();
        let floor: Vec<u64> = history
            .iter()
            .filter_map(|m| m.3)
            .map(|bytes| bytes.max(0) as u64)
            .collect();
        let allowed: Vec<f64> = history
            .iter()
            .filter_map(|m| m.4)
            .filter(|cores| *cores >= 1.0)
            .collect();
        let floor_bytes = percentile(&floor, 90.0).unwrap_or(0);
        let measured_cores = percentile(&allowed, 50.0);
        // Runs are measured with whatever share of the cores they had, so
        // their peaks are not compared as they are: each says what one core
        // added above its largest process, and the prediction is that, for
        // the cores the history was typically given.
        let per_core: Vec<f64> = history
            .iter()
            .filter_map(|m| {
                let cores = m.4.filter(|cores| *cores >= 1.0)?;
                let above = (m.0.max(0) as u64).saturating_sub(m.3?.max(0) as u64);
                Some(above as f64 / cores)
            })
            .collect();
        let every_run_said = per_core.len() == history.len();
        let memory_bytes = match (percentile(&per_core, 90.0), measured_cores) {
            (Some(per_core), Some(cores)) if every_run_said => {
                floor_bytes.saturating_add((per_core * cores) as u64)
            }
            _ => percentile(&memory, 90.0).unwrap_or(DEFAULT_MEMORY),
        };

        let disk_bytes = if repo.is_none() {
            percentile(&disk, 90.0).unwrap_or(REPO_LESS_DISK)
        } else if later_turn {
            // A later turn adds to a checkout that is already there, so only
            // what later turns added says anything about it.
            match self.history_from(&tiers, true).await? {
                Some((later, _)) => {
                    let growth: Vec<u64> = later.iter().map(|m| m.2.max(0) as u64).collect();
                    percentile(&growth, 90.0).unwrap_or(LATER_TURN_DISK)
                }
                None => LATER_TURN_DISK,
            }
        } else {
            percentile(&disk, 90.0).unwrap_or(DEFAULT_DISK)
        };
        Ok(Need {
            // Never zero: a run always takes some memory, so a runner whose
            // live runs reserved all the room fits nothing more beside them.
            memory_bytes: memory_bytes.max(1),
            disk_bytes,
            cpu_cores: percentile(&cpu, 90.0).unwrap_or(DEFAULT_CPU),
            basis,
            floor_bytes,
            measured_cores,
            max_cores: None,
            rank: None,
        })
    }

    /// Writes why a queued run waits, only when the reason changed, so a
    /// runner polling every second does not rewrite the row every second.
    async fn set_wait_reason(&self, run_id: Uuid, reason: &str) -> Result<()> {
        sqlx::query(
            "update runs set wait_reason = ? where id = ? and status = 'queued' and wait_reason is not ?",
        )
        .bind(reason)
        .bind(run_id)
        .bind(reason)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The prediction for `run`, or the defaults when its history cannot be
    /// read: one bad row must not stop every claim.
    async fn predict_or_default(&self, run: &Run) -> Need {
        match self.predict_need(run).await {
            Ok(need) => need,
            Err(error) => {
                tracing::warn!(run_id = %run.id, %error, "could not predict a run's need; assuming the defaults");
                default_need(run.repo_id.is_none(), false)
            }
        }
    }

    /// Keeps what a runner reported, for the Tasks page. A runner with every
    /// slot taken, or a host short of memory, starts nothing, and every
    /// queued run is told so in one write. True when the runner can take a
    /// run now.
    pub async fn report_capacity(&self, capacity: &Capacity) -> Result<bool> {
        if let Ok(mut report) = self.runner_capacity.lock() {
            // What the queue was short of stays until this claim has tried
            // it again, so a reader between the two does not see it vanish.
            let short = report.take().and_then(|report| report.short);
            *report = Some(Report {
                capacity: *capacity,
                at: Utc::now(),
                short: short.filter(|_| capacity.full().is_none() && !capacity.pressure),
            });
        }
        let reason = match capacity.full() {
            Some((running, max)) => slot_reason(running, max),
            None if capacity.pressure => PRESSURE.to_string(),
            None => return Ok(true),
        };
        sqlx::query(
            "update runs set wait_reason = ? where status = 'queued' and wait_reason is not ?",
        )
        .bind(&reason)
        .bind(&reason)
        .execute(&self.db.pool)
        .await?;
        Ok(false)
    }

    /// Hands a queued run to the runner, with the need it was admitted on so
    /// the runner keeps that much room for it. Without a capacity (an older
    /// runner) the oldest queued run goes, as it always did. With one, queued
    /// runs are tried best-ranked first (see [`rank`]) and the first that fits
    /// goes; every run passed over is told why it waits. To do runs are not
    /// tried while the run of a task that is further along waits. A run that
    /// has waited longer than ten minutes holds the queue, so nothing ranked
    /// below it starts before it, as long as it fits an idle runner at all:
    /// one that never fits beside others would hold it for nothing, and starts
    /// once the runner is idle instead.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub async fn claim_run(
        &self,
        runner_id: &str,
        capacity: Option<Capacity>,
    ) -> Result<Option<(Run, Need)>> {
        let Some(capacity) = capacity else {
            let candidate: Option<Run> = sqlx::query_as(
                "select * from runs where status = 'queued' order by created_at limit 1",
            )
            .fetch_optional(&self.db.pool)
            .await?;
            let Some(run) = candidate else {
                return Ok(None);
            };
            let need = self.predict_or_default(&run).await;
            return Ok(self.take(run.id, runner_id).await?.map(|run| (run, need)));
        };
        if !self.report_capacity(&capacity).await? {
            return Ok(None);
        }

        let (live_on_runner,): (i64,) =
            sqlx::query_as("select count(*) from runs where status = 'running' and runner_id = ?")
                .bind(runner_id)
                .fetch_one(&self.db.pool)
                .await?;
        // The runner knows its own live runs best; the table is the fallback
        // for a runner that does not say.
        let live_on_runner = capacity.running.unwrap_or(live_on_runner.max(0) as u32);

        let busy: HashSet<Uuid> =
            sqlx::query_as::<_, (Uuid,)>("select issue_id from runs where status = 'running'")
                .fetch_all(&self.db.pool)
                .await?
                .into_iter()
                .map(|(issue,)| issue)
                .collect();
        let now = Utc::now();
        let queued = rank::order(self.queued_with_standing().await?, now, AGEING_SECS);
        // Runs of one repository by one agent at the same stage of their task
        // are predicted alike, so a long queue reads each history once.
        let mut predicted: HashMap<(Option<Uuid>, Uuid, bool), Need> = HashMap::new();
        // The reason every later run waits, once a run that waited too long
        // holds the queue; and the task whose started work waits, which holds
        // back every To do run after it.
        let mut held: Option<String> = None;
        let mut further_along: Option<String> = None;
        let mut position = 0;
        // What the first run tried lacks, for the Tasks page.
        let mut short: Option<Short> = None;
        for (standing, run) in queued {
            if busy.contains(&run.issue_id) {
                self.set_wait_reason(run.id, HELD_FOR_TASK).await?;
                continue;
            }
            position += 1;
            let hold = match (&held, &further_along) {
                (Some(reason), _) => Some(reason.clone()),
                (None, Some(key)) if !standing.is_underway() => Some(further_along_reason(key)),
                _ => None,
            };
            if let Some(reason) = hold {
                self.set_wait_reason(run.id, &with_position(&reason, position))
                    .await?;
                continue;
            }
            let later_turn = match self.checkout_exists(&run).await {
                Ok(exists) => exists,
                Err(error) => {
                    tracing::warn!(run_id = %run.id, %error, "could not tell whether a run's checkout exists");
                    false
                }
            };
            let key = (run.repo_id, run.agent_id, later_turn);
            let need = match predicted.get(&key) {
                Some(need) => *need,
                None => {
                    let need = match self
                        .predict_for(run.repo_id, run.agent_id, later_turn)
                        .await
                    {
                        Ok(need) => need,
                        Err(error) => {
                            tracing::warn!(run_id = %run.id, %error, "could not predict a run's need; assuming the defaults");
                            default_need(run.repo_id.is_none(), later_turn)
                        }
                    };
                    predicted.insert(key, need);
                    need
                }
            };
            // What it needs with the cores it would get here.
            let predicted_need = need;
            let (mut need, narrow) = fit(need, &capacity, live_on_runner);
            need.rank = Some(standing.to_rank());
            match admit(&need, &capacity, live_on_runner).and_then(|()| narrow.map_or(Ok(()), Err))
            {
                Ok(()) => {
                    if let Some(claimed) = self.take(run.id, runner_id).await? {
                        tracing::info!(
                            run_id = %claimed.id,
                            memory = need.memory_bytes,
                            disk = need.disk_bytes,
                            cpu = need.cpu_cores,
                            max_cores = need.max_cores,
                            basis = need.basis,
                            "claimed a run that fits"
                        );
                        self.note_short(None);
                        return Ok(Some((claimed, need)));
                    }
                }
                Err(reason) => {
                    if position == 1 {
                        short = short_of(predicted_need, &capacity, live_on_runner).map(
                            |(of, bytes)| Short {
                                of,
                                bytes,
                                reason: reason.clone(),
                            },
                        );
                    }
                    self.set_wait_reason(run.id, &with_position(&reason, position))
                        .await?;
                    if standing.is_underway() && further_along.is_none() {
                        further_along = Some(standing.key.clone());
                    }
                    if (now - run.created_at).num_seconds() > FAIRNESS_SECS
                        && capacity.fits_idle(&need)
                    {
                        held = Some(behind_reason(&standing));
                    }
                }
            }
        }
        self.note_short(short);
        Ok(None)
    }

    /// Keeps what the first queued run is short of beside the runner's last
    /// report.
    fn note_short(&self, short: Option<Short>) {
        if let Ok(mut report) = self.runner_capacity.lock() {
            if let Some(report) = report.as_mut() {
                report.short = short;
            }
        }
    }

    /// The queued runs, each with where its task stands, in no particular
    /// order. One query reads the tasks and their milestones' dates.
    async fn queued_with_standing(&self) -> Result<Vec<(Standing, Run)>> {
        let runs: Vec<Run> = sqlx::query_as("select * from runs where status = 'queued'")
            .fetch_all(&self.db.pool)
            .await?;
        let rows: Vec<(Uuid, String, String, String, Option<String>)> = sqlx::query_as(
            "select r.id, i.issue_key, i.status, i.priority, m.target_date
               from runs r join issues i on i.id = r.issue_id
               left join milestones m on m.id = i.milestone_id
              where r.status = 'queued'",
        )
        .fetch_all(&self.db.pool)
        .await?;
        let mut tasks: HashMap<Uuid, _> = rows
            .into_iter()
            .map(|(run, key, status, priority, due)| (run, (key, status, priority, due)))
            .collect();
        Ok(runs
            .into_iter()
            .filter_map(|run| {
                let (key, status, priority, due) = tasks.remove(&run.id)?;
                let status = IssueStatus::parse(&status).unwrap_or(IssueStatus::Backlog);
                let due = due.and_then(|due| NaiveDate::parse_from_str(&due, "%Y-%m-%d").ok());
                Some((
                    Standing::new(status, &priority, due, run.created_at, key),
                    run,
                ))
            })
            .collect())
    }

    /// Claims one queued run atomically: a second claimer finds it taken.
    async fn take(&self, run_id: Uuid, runner_id: &str) -> Result<Option<Run>> {
        let now = Utc::now().to_rfc3339();
        let updated = sqlx::query(
            "update runs set status = 'running', runner_id = ?, claimed_at = ?, started_at = ?, last_heartbeat_at = ?, wait_reason = null where id = ? and status = 'queued'",
        )
        .bind(runner_id)
        .bind(&now)
        .bind(&now)
        .bind(&now)
        .bind(run_id)
        .execute(&self.db.pool)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(None);
        }
        self.run(run_id).await.map(Some)
    }

    /// What the runner last reported, with the runs going and waiting now;
    /// none when no runner reported in the last thirty seconds.
    pub async fn runner_capacity(&self) -> Result<Option<RunnerCapacity>> {
        let report = self
            .runner_capacity
            .lock()
            .ok()
            .and_then(|report| report.clone());
        let Some(report) = report else {
            return Ok(None);
        };
        if (Utc::now() - report.at).num_seconds() > REPORT_FRESH_SECS {
            return Ok(None);
        }
        let (running, waiting): (i64, i64) = sqlx::query_as(
            "select coalesce(sum(status = 'running'), 0), coalesce(sum(status = 'queued'), 0) from runs",
        )
        .fetch_one(&self.db.pool)
        .await?;
        let bytes = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        Ok(Some(RunnerCapacity {
            running,
            waiting,
            free_memory_bytes: bytes(report.capacity.memory_bytes),
            free_disk_bytes: bytes(report.capacity.disk_bytes),
            free_cpu_cores: report.capacity.cpu_cores.max(0.0),
            max_runs: report.capacity.max_runs.map(i64::from),
            paused: report.capacity.paused.map_or(0, i64::from),
            reported_at: report.at,
            short_bytes: report.short.as_ref().map(|short| bytes(short.bytes)),
            short_of: report
                .short
                .as_ref()
                .map(|short| short.of.as_str().to_string()),
            short_reason: report.short.map(|short| short.reason),
        }))
    }

    /// Records what the runner measured of a finished run. Growth below zero
    /// (a turn that deleted more than it built) is stored as none.
    pub(crate) async fn record_resources(
        &self,
        run_id: Uuid,
        peak_memory_bytes: Option<i64>,
        cpu_cores: Option<f64>,
        disk_growth_bytes: Option<i64>,
        resource_scope: Option<&str>,
        (peak_process_bytes, cores_allowed): (Option<i64>, Option<f64>),
    ) -> Result<()> {
        if peak_memory_bytes.is_none() && cpu_cores.is_none() && disk_growth_bytes.is_none() {
            return Ok(());
        }
        sqlx::query(
            "update runs set peak_memory_bytes = coalesce(?, peak_memory_bytes),
                cpu_cores = coalesce(?, cpu_cores),
                disk_growth_bytes = coalesce(?, disk_growth_bytes),
                resource_scope = ?, peak_process_bytes = ?, cores_allowed = ?
              where id = ?",
        )
        .bind(peak_memory_bytes.map(|bytes| bytes.max(0)))
        .bind(
            cpu_cores
                .filter(|cores| cores.is_finite())
                .map(|cores| cores.max(0.0)),
        )
        .bind(disk_growth_bytes.map(|bytes| bytes.max(0)))
        // Only the scope this reader knows is kept: an unknown word must not
        // pass for a measure that is fit to predict from.
        .bind(resource_scope.filter(|scope| *scope == "tree"))
        .bind(peak_process_bytes.map(|bytes| bytes.max(0)))
        .bind(cores_allowed.filter(|cores| cores.is_finite() && *cores >= 1.0))
        .bind(run_id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use chrono::Duration;

    #[test]
    fn the_90th_percentile_is_the_nearest_rank() {
        let ten: Vec<u64> = (1..=10).collect();
        assert_eq!(percentile(&ten, 90.0), Some(9));
        assert_eq!(percentile(&[5u64, 1, 3], 90.0), Some(5));
        assert_eq!(percentile(&[2.5f64], 90.0), Some(2.5));
        let twenty: Vec<u64> = (1..=20).rev().collect();
        assert_eq!(percentile(&twenty, 90.0), Some(18));
        assert_eq!(percentile::<u64>(&[], 90.0), None);
    }

    fn need(memory: u64, disk: u64, cpu: f64) -> Need {
        Need {
            memory_bytes: memory,
            disk_bytes: disk,
            cpu_cores: cpu,
            basis: "test",
            floor_bytes: 0,
            measured_cores: None,
            max_cores: None,
            rank: None,
        }
    }

    fn room(memory: u64, disk: u64, cpu: f64) -> Capacity {
        Capacity {
            memory_bytes: memory,
            disk_bytes: disk,
            cpu_cores: cpu,
            max_runs: Some(4),
            running: Some(0),
            pressure: false,
            idle_memory_bytes: None,
            idle_disk_bytes: None,
            share_cores: None,
            paused: None,
            host_memory_bytes: None,
            host_disk_bytes: None,
            memory_reserve_bytes: None,
            disk_reserve_bytes: None,
        }
    }

    /// Runs split the cores, so what a run needs depends on its share: what
    /// lies above its largest process follows the cores, the rest does not.
    #[test]
    fn a_need_is_scaled_to_the_share_of_cores_the_run_would_get() {
        let gb = 1_000_000_000;
        let measured = Need {
            floor_bytes: gb,
            measured_cores: Some(8.0),
            ..need(5 * gb, gb, 1.0)
        };
        assert_eq!(measured.for_share(Some(8.0)).memory_bytes, 5 * gb);
        assert_eq!(measured.for_share(Some(4.0)).memory_bytes, 3 * gb);
        assert_eq!(measured.for_share(Some(2.0)).memory_bytes, 2 * gb);
        // Less than a core is still a core's worth, and never under the floor.
        assert_eq!(measured.for_share(Some(0.5)).memory_bytes, gb + 4 * gb / 8);
        // Measured with few cores, it needs more with many.
        let small = Need {
            measured_cores: Some(2.0),
            ..measured
        };
        assert_eq!(small.for_share(Some(4.0)).memory_bytes, 9 * gb);
        // Nothing to scale by: a runner that does not split, a history that
        // did not say, a floor above the peak.
        assert_eq!(measured.for_share(None).memory_bytes, 5 * gb);
        assert_eq!(
            need(5 * gb, gb, 1.0).for_share(Some(2.0)).memory_bytes,
            5 * gb
        );
        let odd = Need {
            floor_bytes: 9 * gb,
            ..measured
        };
        assert_eq!(odd.for_share(Some(2.0)).memory_bytes, 5 * gb);
    }

    /// A runner that splits its cores never keeps a run waiting for CPU while
    /// one more run still leaves each a whole core.
    #[test]
    fn a_runner_that_splits_its_cores_admits_by_memory_and_disk() {
        let gb = 1_000_000_000;
        let splitting = Capacity {
            share_cores: Some(2.0),
            ..beside_one(3 * gb, 2 * gb, 0.0)
        };
        assert_eq!(admit(&need(2 * gb, gb, 3.0), &splitting, 1), Ok(()));
        assert!(admit(&need(4 * gb, gb, 3.0), &splitting, 1)
            .unwrap_err()
            .starts_with("Waiting for memory"));
        let crowded = Capacity {
            share_cores: Some(0.8),
            ..splitting
        };
        assert_eq!(
            admit(&need(gb, gb, 1.0), &crowded, 4),
            Err("Waiting for CPU: every core already has a run".to_string())
        );
    }

    /// A build that needs more memory than the host has at every core is
    /// started on the cores it fits, not started to run the host out.
    #[test]
    fn a_run_that_does_not_fit_every_core_starts_on_fewer() {
        let gb = 1_000_000_000;
        // 10 GB on 8 cores, 2 GB of it in one process: 1 GB a core above it.
        let build = Need {
            floor_bytes: 2 * gb,
            measured_cores: Some(8.0),
            ..need(10 * gb, gb, 1.0)
        };
        let idle = Capacity {
            share_cores: Some(8.0),
            idle_memory_bytes: Some(7 * gb),
            ..room(7 * gb, 50 * gb, 8.0)
        };
        let (alone, wait) = fit(build, &idle, 0);
        assert_eq!(alone.max_cores, Some(5));
        assert_eq!(alone.memory_bytes, 7 * gb);
        assert_eq!(wait, None);
        assert_eq!(admit(&alone, &idle, 0), Ok(()));

        // Room for every core: no limit at all.
        let roomy = Capacity {
            idle_memory_bytes: Some(12 * gb),
            ..idle
        };
        let (wide, _) = fit(build, &roomy, 0);
        assert_eq!(wide.max_cores, None);
        assert_eq!(wide.memory_bytes, 10 * gb);

        // An idle runner takes the run even when one core is too many.
        let tiny = Capacity {
            idle_memory_bytes: Some(gb),
            ..idle
        };
        let (squeezed, wait) = fit(build, &tiny, 0);
        assert_eq!(squeezed.max_cores, Some(1));
        assert_eq!(wait, None);

        // Nothing says how its memory follows its cores: left as it is.
        let (plain, wait) = fit(need(10 * gb, gb, 1.0), &idle, 0);
        assert_eq!((plain.max_cores, plain.memory_bytes), (None, 10 * gb));
        assert_eq!(wait, None);
    }

    /// Beside another run, a run takes the cores the room left allows, and
    /// waits when that is less than half its even share.
    #[test]
    fn beside_others_a_run_narrows_a_little_or_waits() {
        let gb = 1_000_000_000;
        let build = Need {
            floor_bytes: 2 * gb,
            measured_cores: Some(8.0),
            ..need(10 * gb, gb, 1.0)
        };
        let beside = |free: u64| Capacity {
            share_cores: Some(4.0),
            idle_memory_bytes: Some(12 * gb),
            running: Some(1),
            ..room(free, 50 * gb, 8.0)
        };
        // Its even share fits: it may widen to every core once alone.
        let (even, wait) = fit(build, &beside(6 * gb), 1);
        assert_eq!((even.max_cores, even.memory_bytes), (None, 6 * gb));
        assert_eq!(wait, None);
        // Three of its four cores fit: it starts, and stays at three.
        let (narrowed, wait) = fit(build, &beside(5 * gb), 1);
        assert_eq!(
            (narrowed.max_cores, narrowed.memory_bytes),
            (Some(3), 5 * gb)
        );
        assert_eq!(wait, None);
        assert_eq!(admit(&narrowed, &beside(5 * gb), 1), Ok(()));
        // One of four is too narrow to be worth starting beside the other.
        let (thin, wait) = fit(build, &beside(3 * gb), 1);
        assert_eq!(thin.max_cores, Some(1));
        assert!(wait
            .unwrap()
            .starts_with("Waiting for memory: room for 1 of its 4 cores"));
        // Not even one fits: the usual wait for memory.
        let (none, wait) = fit(build, &beside(gb), 1);
        assert_eq!(wait, None);
        assert!(admit(&none, &beside(gb), 1)
            .unwrap_err()
            .starts_with("Waiting for memory: needs ~3.0 GB"));
        // A host that only has room for five cores alone: the even share of
        // four is under that, and the limit once alone is five.
        let small = Capacity {
            idle_memory_bytes: Some(7 * gb),
            ..beside(6 * gb)
        };
        assert_eq!(fit(build, &small, 1).0.max_cores, Some(5));
    }

    /// [`room`] on a runner that already has one run live.
    fn beside_one(memory: u64, disk: u64, cpu: f64) -> Capacity {
        Capacity {
            running: Some(1),
            ..room(memory, disk, cpu)
        }
    }

    #[test]
    fn a_run_that_fits_is_admitted_and_one_that_does_not_says_why() {
        let gb = 1_000_000_000;
        assert_eq!(
            admit(&need(2 * gb, gb, 1.0), &room(3 * gb, 2 * gb, 2.0), 1),
            Ok(())
        );
        assert_eq!(
            admit(
                &need(2_400_000_000, gb, 1.0),
                &room(1_100_000_000, 9 * gb, 4.0),
                1
            ),
            Err("Waiting for memory: needs ~2.4 GB, 1.1 GB free".to_string())
        );
        assert_eq!(
            admit(&need(gb, 4_300_000_000, 1.0), &room(9 * gb, 2 * gb, 4.0), 1),
            Err("Waiting for disk: needs ~4.3 GB, 2.0 GB free".to_string())
        );
        assert_eq!(
            admit(&need(gb, gb, 1.0), &room(9 * gb, 9 * gb, 0.4), 1),
            Err("Waiting for CPU: needs ~1.0 cores, 0.4 free".to_string())
        );
        let full = Capacity {
            running: Some(4),
            ..room(9 * gb, 9 * gb, 8.0)
        };
        assert_eq!(
            admit(&need(gb, gb, 1.0), &full, 4),
            Err("Waiting for a free slot: 4 of 4 runs are going".to_string())
        );
    }

    /// An idle runner takes the run whatever its need, as the loop did before
    /// runs shared the host: a host smaller than the defaults, a disk whose
    /// reserve leaves nothing, or busy cores never stop the one run. Only a
    /// host short of memory starts nothing.
    #[test]
    fn an_idle_runner_takes_a_run_unless_it_is_short_of_memory() {
        let gb = 1_000_000_000;
        // A 4 GB host: 3 GiB of defaults never fit in what is left after the
        // reserve, and the run starts anyway.
        assert_eq!(
            admit(&need(3 * GIB, 4 * GIB, 1.0), &room(2 * gb, 0, -1.0), 0),
            Ok(())
        );
        let pressed = Capacity {
            pressure: true,
            ..room(0, 9 * gb, 8.0)
        };
        assert_eq!(
            admit(&need(gb, gb, 1.0), &pressed, 0),
            Err("Waiting for memory: the host is short of memory".to_string())
        );
        assert_eq!(
            admit(&need(gb, gb, 1.0), &pressed, 1),
            Err("Waiting for memory: the host is short of memory".to_string())
        );
    }

    const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

    struct World {
        directory: std::path::PathBuf,
        engine: Engine,
        workspace: Uuid,
        project: Uuid,
        repo: Uuid,
        developer: Uuid,
        tester: Uuid,
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    /// A repository with two agents, both of which passed preflight on it.
    async fn world(tag: &str) -> World {
        let directory =
            std::env::temp_dir().join(format!("hulahoop-capacity-{tag}-{}", Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        let (project, repo, developer, tester) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let now = Utc::now() - Duration::hours(2);
        sqlx::query(
            "insert into projects (id, workspace_id, name, created_at) values (?,?,'Keep',?)",
        )
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
        for (agent, name) in [(developer, "Developer"), (tester, "Tester")] {
            sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(agent).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
            sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
                .bind(agent).bind(repo).bind(now).execute(&db.pool).await.unwrap();
        }
        let engine = Engine::new(db);
        engine.set_workflow(workspace, DOC).await.unwrap();
        World {
            directory,
            engine,
            workspace,
            project,
            repo,
            developer,
            tester,
        }
    }

    /// A task in progress, on the world's repository or on none.
    async fn task(world: &World, number: i64, on_repo: bool) -> Uuid {
        let issue = Uuid::now_v7();
        let now = Utc::now();
        let (project, repo) = if on_repo {
            (Some(world.project), Some(world.repo))
        } else {
            (None, None)
        };
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(world.workspace).bind(project).bind(repo)
            .bind(format!("KEP-{number}")).bind(number).bind(now).bind(now)
            .execute(&world.engine.db.pool).await.unwrap();
        issue
    }

    /// A finished run on `issue` that measured what it used.
    async fn measured(
        world: &World,
        issue: Uuid,
        repo: Option<Uuid>,
        agent: Uuid,
        (memory, cpu, disk): (i64, f64, i64),
    ) {
        let at = Utc::now() - Duration::minutes(30);
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, finished_at, peak_memory_bytes, cpu_cores, disk_growth_bytes, resource_scope) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?,?,?,?,?,'tree')")
            .bind(Uuid::now_v7()).bind(issue).bind(repo).bind(agent)
            .bind(crate::db::now_rfc3339()).bind(at).bind(memory).bind(cpu).bind(disk)
            .execute(&world.engine.db.pool).await.unwrap();
        // Distinct creation times keep "the first run of its task" well defined.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }

    /// A measured run that also says its largest process and its cores.
    async fn measured_on(world: &World, number: i64, memory: i64, process: i64, cores: f64) {
        let issue = task(world, number, true).await;
        measured(
            world,
            issue,
            Some(world.repo),
            world.developer,
            (memory, 1.0, 10),
        )
        .await;
        sqlx::query("update runs set peak_process_bytes = ?, cores_allowed = ? where issue_id = ?")
            .bind(process)
            .bind(cores)
            .bind(issue)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
    }

    /// Runs measured on different shares of the cores agree on what a core
    /// adds; their peaks alone would not, and the widest would be scaled as
    /// if it were measured on the typical share.
    #[tokio::test]
    async fn runs_measured_on_different_shares_predict_per_core() {
        let world = world("per-core").await;
        // 200 in one process and 100 a core, on 8, 4 and 4 cores.
        measured_on(&world, 20, 1000, 200, 8.0).await;
        measured_on(&world, 21, 600, 200, 4.0).await;
        measured_on(&world, 22, 600, 200, 4.0).await;
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        let need = world.engine.predict_need(&run).await.unwrap();
        assert_eq!(need.measured_cores, Some(4.0));
        assert_eq!(need.floor_bytes, 200);
        assert_eq!(need.memory_bytes, 600);
        assert_eq!(need.for_share(Some(8.0)).memory_bytes, 1000);
    }

    async fn queued(world: &World, issue: Uuid, agent: Uuid) -> Run {
        world
            .engine
            .start_run(issue, Some(agent), None)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_run_with_no_history_is_given_the_defaults() {
        let world = world("defaults").await;
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        let need = world.engine.predict_need(&run).await.unwrap();
        assert_eq!(need.basis, "defaults");
        assert_eq!(need.memory_bytes, 3 * GIB);
        assert_eq!(need.disk_bytes, 4 * GIB);
        assert_eq!(need.cpu_cores, 1.0);

        let scratch = task(&world, 2, false).await;
        let run = queued(&world, scratch, world.developer).await;
        let need = world.engine.predict_need(&run).await.unwrap();
        assert_eq!(
            need.disk_bytes,
            512 * MIB,
            "a repo-less run gets a scratch directory"
        );
    }

    #[tokio::test]
    async fn a_prediction_reads_the_closest_history_with_enough_runs() {
        let world = world("tiers").await;
        // Two runs by the developer are too few; with the tester's three the
        // repository has five, and its 90th percentile is the prediction.
        for (n, memory) in [(10, 100), (11, 200)] {
            let issue = task(&world, n, true).await;
            measured(
                &world,
                issue,
                Some(world.repo),
                world.developer,
                (memory, 0.5, 10),
            )
            .await;
        }
        for (n, memory) in [(12, 300), (13, 400), (14, 500)] {
            let issue = task(&world, n, true).await;
            measured(
                &world,
                issue,
                Some(world.repo),
                world.tester,
                (memory, 2.0, 20),
            )
            .await;
        }
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        let need = world.engine.predict_need(&run).await.unwrap();
        assert_eq!(need.basis, "repository");
        assert_eq!(need.memory_bytes, 500);
        assert_eq!(need.cpu_cores, 2.0);
        assert_eq!(need.disk_bytes, 20);

        // A third developer run makes the developer's own history enough.
        let issue = task(&world, 15, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (150, 0.25, 5),
        )
        .await;
        let need = world.engine.predict_need(&run).await.unwrap();
        assert_eq!(need.basis, "repository and agent");
        assert_eq!(need.memory_bytes, 200);
        assert_eq!(need.cpu_cores, 0.5);
    }

    #[tokio::test]
    async fn a_later_turn_predicts_only_what_later_turns_added() {
        let world = world("later-turn").await;
        for n in 10..13 {
            let issue = task(&world, n, true).await;
            measured(
                &world,
                issue,
                Some(world.repo),
                world.developer,
                (100, 1.0, 9_000),
            )
            .await;
        }
        // The task already ran once, so its checkout exists. No later turn in
        // the history yet: a gigabyte is assumed.
        let issue = task(&world, 1, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (100, 1.0, 9_000),
        )
        .await;
        let run = queued(&world, issue, world.developer).await;
        assert_eq!(
            world.engine.predict_need(&run).await.unwrap().disk_bytes,
            GIB
        );

        for n in 10..13 {
            let issue = task(&world, n + 10, true).await;
            measured(
                &world,
                issue,
                Some(world.repo),
                world.developer,
                (100, 1.0, 9_000),
            )
            .await;
            measured(
                &world,
                issue,
                Some(world.repo),
                world.developer,
                (100, 1.0, 70),
            )
            .await;
        }
        assert_eq!(
            world.engine.predict_need(&run).await.unwrap().disk_bytes,
            70
        );
    }

    #[tokio::test]
    async fn two_runs_on_one_repository_both_start_when_there_is_room() {
        let world = world("same-repo").await;
        let first = task(&world, 1, true).await;
        let second = task(&world, 2, true).await;
        let a = queued(&world, first, world.developer).await;
        let b = queued(&world, second, world.developer).await;
        assert_eq!(a.repo_id, b.repo_id);

        let plenty = room(64 * GIB, 500 * GIB, 16.0);
        let (claimed, need) = world
            .engine
            .claim_run("r1", Some(plenty))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, a.id);
        assert_eq!(need.basis, "defaults", "the need it was admitted on");
        let busy = Capacity {
            running: Some(1),
            ..plenty
        };
        let claimed = world.engine.claim_run("r1", Some(busy)).await.unwrap();
        assert_eq!(claimed.map(|(run, _)| run.id), Some(b.id));
        assert!(world.engine.runner_capacity().await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_claim_without_capacity_takes_the_oldest_run_as_before() {
        let world = world("old-runner").await;
        let first = task(&world, 1, true).await;
        let second = task(&world, 2, true).await;
        let a = queued(&world, first, world.developer).await;
        queued(&world, second, world.developer).await;
        let (claimed, need) = world.engine.claim_run("old", None).await.unwrap().unwrap();
        assert_eq!(claimed.id, a.id);
        assert_eq!(
            need.memory_bytes,
            3 * GIB,
            "an old runner still learns the need"
        );
        assert_eq!(claimed.status, "running");
        assert!(
            world.engine.runner_capacity().await.unwrap().is_none(),
            "an old runner reports nothing"
        );
    }

    #[tokio::test]
    async fn a_run_that_does_not_fit_waits_with_its_reason_until_it_does() {
        let world = world("waits").await;
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        let tight = beside_one(1_100_000_000, 500 * GIB, 8.0);
        assert!(world
            .engine
            .claim_run("r1", Some(tight))
            .await
            .unwrap()
            .is_none());
        let waiting = world.engine.run(run.id).await.unwrap();
        assert_eq!(
            waiting.wait_reason.as_deref(),
            Some("Waiting for memory: needs ~3.2 GB, 1.1 GB free")
        );
        // The Tasks page is told how much more room would start it.
        let report = world.engine.runner_capacity().await.unwrap().unwrap();
        assert_eq!(
            (report.short_bytes, report.short_of.as_deref()),
            (Some(3 * GIB as i64 - 1_100_000_000), Some("memory"))
        );
        assert_eq!(report.short_reason, waiting.wait_reason);

        let claimed = world
            .engine
            .claim_run("r1", Some(beside_one(8 * GIB, 500 * GIB, 8.0)))
            .await
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(claimed.id, run.id);
        assert_eq!(claimed.wait_reason, None, "a claimed run waits for nothing");
        let report = world.engine.runner_capacity().await.unwrap().unwrap();
        assert_eq!(report.short_bytes, None, "nothing is left waiting for room");
    }

    /// What a waiting run is short of is the least that would start it: its
    /// memory on half its even share of the cores, or the disk it lacks.
    #[test]
    fn a_waiting_run_is_short_by_what_would_start_it() {
        let gb = 1_000_000_000;
        // Two gigabytes whatever its cores, one more for each of them.
        let build = Need {
            floor_bytes: 2 * gb,
            measured_cores: Some(8.0),
            ..need(10 * gb, gb, 1.0)
        };
        let beside = |free: u64| Capacity {
            share_cores: Some(4.0),
            idle_memory_bytes: Some(12 * gb),
            running: Some(1),
            ..room(free, 50 * gb, 8.0)
        };
        // Its even share is four cores, so it starts on two: four gigabytes.
        assert_eq!(short_of(build, &beside(6 * gb), 1), None);
        assert_eq!(
            short_of(build, &beside(3 * gb), 1),
            Some((ShortOf::Memory, gb)),
            "room for one core is still too narrow to start on"
        );
        assert_eq!(
            short_of(build, &beside(gb), 1),
            Some((ShortOf::Memory, 3 * gb))
        );
        // Memory fits, the disk does not.
        let no_disk = Capacity {
            disk_bytes: gb / 4,
            ..beside(6 * gb)
        };
        assert_eq!(
            short_of(build, &no_disk, 1),
            Some((ShortOf::Disk, gb - gb / 4))
        );
        // Alone it starts whatever the room, and a full or pressed runner is
        // not short of room: more of it would start nothing.
        assert_eq!(short_of(build, &beside(gb), 0), None);
        let full = Capacity {
            max_runs: Some(1),
            ..beside(gb)
        };
        assert_eq!(short_of(build, &full, 1), None);
        let pressed = Capacity {
            pressure: true,
            ..beside(gb)
        };
        assert_eq!(short_of(build, &pressed, 1), None);
        // A run whose history does not say how memory follows cores is
        // short by its whole need.
        assert_eq!(
            short_of(need(10 * gb, gb, 1.0), &beside(gb), 1),
            Some((ShortOf::Memory, 9 * gb))
        );
    }

    #[tokio::test]
    async fn a_run_that_waited_too_long_is_not_overtaken() {
        let world = world("fairness").await;
        // The repository's runs are big; repo-less runs of the developer are
        // small, so a newer repo-less run would fit where the older one does not.
        for n in 10..13 {
            let issue = task(&world, n, true).await;
            measured(
                &world,
                issue,
                Some(world.repo),
                world.developer,
                (6_000_000_000, 1.0, 1_000),
            )
            .await;
            let scratch = task(&world, n + 10, false).await;
            measured(
                &world,
                scratch,
                None,
                world.developer,
                (100_000_000, 0.1, 1_000),
            )
            .await;
        }
        let big = task(&world, 1, true).await;
        let small = task(&world, 2, false).await;
        let older = queued(&world, big, world.developer).await;
        let newer = queued(&world, small, world.developer).await;
        // Beside one live run there is room for the small run only; an idle
        // runner would have room for the big one too.
        let half = Capacity {
            idle_memory_bytes: Some(8 * GIB),
            idle_disk_bytes: Some(500 * GIB),
            ..beside_one(3 * GIB, 500 * GIB, 8.0)
        };

        // A fresh wait lets the small run go first.
        let claimed = world.engine.claim_run("r1", Some(half)).await.unwrap();
        assert_eq!(claimed.map(|(run, _)| run.id), Some(newer.id));
        sqlx::query("update runs set status = 'queued', runner_id = null where id = ?")
            .bind(newer.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();

        // Ten minutes on, the big run holds the queue.
        let long_ago = Utc::now() - Duration::minutes(11);
        sqlx::query("update runs set created_at = ? where id = ?")
            .bind(long_ago)
            .bind(older.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        assert!(world
            .engine
            .claim_run("r1", Some(half))
            .await
            .unwrap()
            .is_none());
        let held = world.engine.run(newer.id).await.unwrap();
        assert!(
            held.wait_reason
                .as_deref()
                .unwrap()
                .starts_with("behind KEP-1 ("),
            "the held run names the task it waits behind: {:?}",
            held.wait_reason
        );
        let older = world.engine.run(older.id).await.unwrap();
        assert!(older
            .wait_reason
            .unwrap()
            .starts_with("Waiting for memory: needs ~6.0 GB"));

        // A run bigger than an idle runner's room never fits beside another,
        // so it holds nothing back; it starts once the runner is idle.
        let small_host = Capacity {
            idle_memory_bytes: Some(5 * GIB),
            ..half
        };
        let claimed = world
            .engine
            .claim_run("r1", Some(small_host))
            .await
            .unwrap();
        assert_eq!(claimed.map(|(run, _)| run.id), Some(newer.id));
        let idle = Capacity {
            running: Some(0),
            ..small_host
        };
        let claimed = world.engine.claim_run("r2", Some(idle)).await.unwrap();
        assert_eq!(claimed.map(|(run, _)| run.id), Some(older.id));
    }

    /// An idle runner takes the oldest run even when its prediction is bigger
    /// than the host's room, so a small host still works one run at a time;
    /// a host short of memory takes nothing.
    #[tokio::test]
    async fn an_idle_runner_never_stalls_on_a_big_prediction() {
        let world = world("idle").await;
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        let pressed = Capacity {
            pressure: true,
            ..room(0, 0, 2.0)
        };
        assert!(world
            .engine
            .claim_run("r1", Some(pressed))
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            world
                .engine
                .run(run.id)
                .await
                .unwrap()
                .wait_reason
                .as_deref(),
            Some("Waiting for memory: the host is short of memory")
        );
        let small = room(GIB, 0, 1.0);
        let (claimed, need) = world
            .engine
            .claim_run("r1", Some(small))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, run.id);
        assert!(need.memory_bytes > small.memory_bytes);
    }

    /// A runner with every slot taken claims nothing, and every queued run
    /// says why in one write; its report still reaches the Tasks page.
    #[tokio::test]
    async fn a_full_runner_takes_nothing_and_says_so() {
        let world = world("full").await;
        let first = task(&world, 1, true).await;
        let second = task(&world, 2, true).await;
        let a = queued(&world, first, world.developer).await;
        let b = queued(&world, second, world.developer).await;
        let full = Capacity {
            running: Some(4),
            ..room(64 * GIB, 500 * GIB, 16.0)
        };
        assert!(!world.engine.report_capacity(&full).await.unwrap());
        assert!(world
            .engine
            .claim_run("r1", Some(full))
            .await
            .unwrap()
            .is_none());
        for run in [a.id, b.id] {
            assert_eq!(
                world.engine.run(run).await.unwrap().wait_reason.as_deref(),
                Some("Waiting for a free slot: 4 of 4 runs are going")
            );
        }
        let report = world.engine.runner_capacity().await.unwrap().unwrap();
        assert_eq!(report.max_runs, Some(4));
    }

    /// A history that cannot be read costs the run its prediction, not the
    /// claim: the run is admitted on the defaults.
    #[tokio::test]
    async fn a_prediction_that_fails_falls_back_to_the_defaults() {
        let world = world("broken-history").await;
        for n in 10..13 {
            let issue = task(&world, n, true).await;
            measured(
                &world,
                issue,
                Some(world.repo),
                world.developer,
                (1, 1.0, 1),
            )
            .await;
        }
        // A row no prediction can read.
        sqlx::query("update runs set peak_memory_bytes = 'a lot' where repo_id = ?")
            .bind(world.repo)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        assert!(world.engine.predict_need(&run).await.is_err());
        let (claimed, need) = world
            .engine
            .claim_run("r1", Some(beside_one(64 * GIB, 500 * GIB, 16.0)))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, run.id);
        assert_eq!(need.basis, "defaults");
        assert_eq!(need.memory_bytes, 3 * GIB);
    }

    /// A task whose checkout was cleaned up since its last run (it moved to
    /// another repository) makes a fresh one, so its next run is predicted
    /// the whole checkout.
    #[tokio::test]
    async fn a_cleaned_up_checkout_is_predicted_in_full() {
        let world = world("cleaned").await;
        let issue = task(&world, 1, true).await;
        measured(
            &world,
            issue,
            Some(world.repo),
            world.developer,
            (1, 1.0, 1),
        )
        .await;
        let run = queued(&world, issue, world.developer).await;
        assert_eq!(
            world.engine.predict_need(&run).await.unwrap().disk_bytes,
            GIB
        );
        sqlx::query("insert into runner_jobs (id, repo_id, issue_id, kind, payload, status, created_at) values (?,?,?,'cleanup','{}','succeeded',?)")
            .bind(Uuid::now_v7()).bind(world.repo).bind(issue).bind(crate::db::now_rfc3339())
            .execute(&world.engine.db.pool).await.unwrap();
        assert_eq!(
            world.engine.predict_need(&run).await.unwrap().disk_bytes,
            4 * GIB
        );
    }

    /// A start the server refuses spends no turn: the task keeps every turn
    /// its workflow allows for the run that does start.
    #[tokio::test]
    async fn a_refused_start_does_not_spend_a_turn() {
        let world = world("refused").await;
        let issue = task(&world, 1, true).await;
        sqlx::query("delete from agent_preflight")
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        let task_row = world.engine.issue(issue).await.unwrap();
        assert!(world
            .engine
            .dispatch_if_agent_owns(&task_row)
            .await
            .is_err());
        let after = world.engine.issue(issue).await.unwrap();
        assert_eq!(after.turns_used, 0);

        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
            .bind(world.developer).bind(world.repo).bind(Utc::now())
            .execute(&world.engine.db.pool).await.unwrap();
        world.engine.dispatch_if_agent_owns(&after).await.unwrap();
        assert_eq!(world.engine.issue(issue).await.unwrap().turns_used, 1);
        // The turn was spent with the run, so a run that fails at once gets
        // it back however soon it fails.
        world.engine.refund_turn(issue, world.developer).await;
        assert_eq!(world.engine.issue(issue).await.unwrap().turns_used, 0);
    }

    /// The heartbeat's reply says what the server thinks of the run, so a
    /// runner stops a run that was cancelled; an exited agent's group is
    /// forgotten, so a cancel never signals a number reused since.
    #[tokio::test]
    async fn a_heartbeat_answers_with_the_run_status() {
        let world = world("heartbeat").await;
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        world.engine.claim_run("r1", None).await.unwrap().unwrap();
        let beat = world
            .engine
            .heartbeat(run.id, Some(4_242_424), Some(4_242_424))
            .await
            .unwrap();
        assert_eq!(beat.as_deref(), Some("running"));
        assert_eq!(
            world.engine.run(run.id).await.unwrap().pgid,
            Some(4_242_424)
        );
        world.engine.heartbeat(run.id, None, None).await.unwrap();
        assert_eq!(
            world.engine.run(run.id).await.unwrap().pgid,
            Some(4_242_424)
        );
        world
            .engine
            .heartbeat(run.id, Some(0), Some(0))
            .await
            .unwrap();
        let cleared = world.engine.run(run.id).await.unwrap();
        assert_eq!((cleared.pid, cleared.pgid), (None, None));
        world.engine.cancel_run(run.id).await.unwrap();
        let beat = world.engine.heartbeat(run.id, None, None).await.unwrap();
        assert_eq!(beat.as_deref(), Some("cancelled"));
        assert_eq!(
            world
                .engine
                .heartbeat(Uuid::now_v7(), None, None)
                .await
                .unwrap(),
            None
        );
    }

    /// Runs measured over the agent's own process group missed the builds
    /// the agent started, so they say nothing of what the next run needs.
    #[tokio::test]
    async fn runs_measured_over_the_agents_group_alone_predict_nothing() {
        let world = world("scope").await;
        let issue = task(&world, 1, true).await;
        for _ in 0..4 {
            measured(
                &world,
                issue,
                Some(world.repo),
                world.developer,
                (130_000_000, 1.0, 0),
            )
            .await;
        }
        sqlx::query("update runs set resource_scope = null")
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        let run = queued(&world, issue, world.developer).await;
        let need = world.engine.predict_need(&run).await.unwrap();
        assert_eq!(need.basis, "defaults");
        assert_eq!(need.memory_bytes, DEFAULT_MEMORY);

        sqlx::query("update runs set resource_scope = 'tree' where finished_at is not null")
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        let need = world.engine.predict_need(&run).await.unwrap();
        assert_eq!(need.basis, "repository and agent");
        assert_eq!(need.memory_bytes, 130_000_000);
    }

    /// The scope a runner names is kept only when it is the one known here.
    #[tokio::test]
    async fn a_completion_says_what_its_measures_cover() {
        let world = world("scoped").await;
        let issue = task(&world, 1, true).await;
        let scope_of = |scope: serde_json::Value| {
            let world = &world;
            async move {
                let run = queued(world, issue, world.developer).await;
                let mut body = serde_json::json!({
                    "status": "failed", "error": "boom",
                    "peakMemoryBytes": 5, "cpuCores": 1.0, "diskGrowthBytes": 1,
                });
                if !scope.is_null() {
                    body["resourceScope"] = scope;
                }
                let completion: crate::engine::RunCompletion =
                    serde_json::from_value(body).unwrap();
                world.engine.complete_run(run.id, completion).await.unwrap();
                let (scope,): (Option<String>,) =
                    sqlx::query_as("select resource_scope from runs where id = ?")
                        .bind(run.id)
                        .fetch_one(&world.engine.db.pool)
                        .await
                        .unwrap();
                scope
            }
        };
        assert_eq!(
            scope_of(serde_json::json!("tree")).await.as_deref(),
            Some("tree")
        );
        assert_eq!(scope_of(serde_json::Value::Null).await, None);
        assert_eq!(scope_of(serde_json::json!("everything")).await, None);
    }

    #[tokio::test]
    async fn a_finished_run_keeps_what_it_measured() {
        let world = world("measured").await;
        let issue = task(&world, 1, true).await;
        let run = queued(&world, issue, world.developer).await;
        let completion: crate::engine::RunCompletion = serde_json::from_value(serde_json::json!({
            "status": "failed",
            "error": "boom",
            "peakMemoryBytes": 1_500_000_000i64,
            "cpuCores": 1.5,
            "diskGrowthBytes": -20,
        }))
        .unwrap();
        world.engine.complete_run(run.id, completion).await.unwrap();
        let run = world.engine.run(run.id).await.unwrap();
        assert_eq!(run.peak_memory_bytes, Some(1_500_000_000));
        assert_eq!(run.cpu_cores, Some(1.5));
        assert_eq!(
            run.disk_growth_bytes,
            Some(0),
            "a shrinking checkout grew by nothing"
        );
    }

    // ---- Ranking: finish started work first ----

    /// Sets what the ranking looks at on a task: its status, priority and
    /// the target date of a milestone it belongs to.
    async fn standing(world: &World, issue: Uuid, status: &str, priority: &str, due: Option<&str>) {
        let pool = &world.engine.db.pool;
        let milestone = match due {
            Some(date) => {
                let id = Uuid::now_v7();
                let now = Utc::now();
                sqlx::query("insert into milestones (id, workspace_id, title, target_date, created_at, updated_at) values (?,?,'M',?,?,?)")
                    .bind(id).bind(world.workspace).bind(date).bind(now).bind(now)
                    .execute(pool).await.unwrap();
                Some(id)
            }
            None => None,
        };
        sqlx::query("update issues set status = ?, priority = ?, milestone_id = ? where id = ?")
            .bind(status)
            .bind(priority)
            .bind(milestone)
            .bind(issue)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn queued_ago(world: &World, issue: Uuid, minutes: i64) -> Run {
        let run = queued(world, issue, world.developer).await;
        sqlx::query("update runs set created_at = ? where id = ?")
            .bind(Utc::now() - Duration::minutes(minutes))
            .bind(run.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        run
    }

    /// Room beside one live run for exactly one default run.
    fn one_slot() -> Capacity {
        beside_one(4 * GIB, 500 * GIB, 8.0)
    }

    async fn claimed_with(world: &World, capacity: Capacity) -> Option<Uuid> {
        world
            .engine
            .claim_run("r1", Some(capacity))
            .await
            .unwrap()
            .map(|(run, _)| run.id)
    }

    /// Done when 1.
    #[tokio::test]
    async fn the_run_of_a_task_in_review_starts_before_an_older_to_do_run() {
        let world = world("rank-status").await;
        let todo = task(&world, 1, true).await;
        let review = task(&world, 2, true).await;
        let in_progress = task(&world, 3, true).await;
        let a = queued_ago(&world, todo, 5).await;
        let b = queued_ago(&world, in_progress, 4).await;
        let c = queued_ago(&world, review, 3).await;
        standing(&world, todo, "todo", "urgent", Some("2026-01-01")).await;
        standing(&world, in_progress, "in_progress", "low", None).await;
        standing(&world, review, "in_review", "low", None).await;
        // Status outranks due date and priority.
        assert_eq!(claimed_with(&world, one_slot()).await, Some(c.id));
        sqlx::query("update runs set status = 'succeeded' where id = ?")
            .bind(c.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        assert_eq!(claimed_with(&world, one_slot()).await, Some(b.id));
        sqlx::query("update runs set status = 'succeeded' where id = ?")
            .bind(b.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        assert_eq!(claimed_with(&world, one_slot()).await, Some(a.id));
    }

    /// Done when 2: due date, then priority, then age.
    #[tokio::test]
    async fn within_a_status_due_date_then_priority_then_age_decide() {
        // Earlier milestone date first, even when queued later and less urgent;
        // a dated task before an undated one.
        let world = world("rank-due").await;
        let undated = task(&world, 1, true).await;
        let late = task(&world, 2, true).await;
        let early = task(&world, 3, true).await;
        queued_ago(&world, undated, 9).await;
        queued_ago(&world, late, 8).await;
        let expected = queued_ago(&world, early, 7).await;
        standing(&world, undated, "in_progress", "urgent", None).await;
        standing(&world, late, "in_progress", "urgent", Some("2026-09-01")).await;
        standing(&world, early, "in_progress", "low", Some("2026-03-01")).await;
        assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));

        // No dates: the higher priority first.
        let world = self::world("rank-priority").await;
        let low = task(&world, 1, true).await;
        let high = task(&world, 2, true).await;
        let medium = task(&world, 3, true).await;
        queued_ago(&world, low, 9).await;
        queued_ago(&world, medium, 8).await;
        let expected = queued_ago(&world, high, 7).await;
        standing(&world, low, "in_progress", "low", None).await;
        standing(&world, medium, "in_progress", "medium", None).await;
        standing(&world, high, "in_progress", "high", None).await;
        assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));

        // Otherwise the older run.
        let world = self::world("rank-age").await;
        let newer = task(&world, 1, true).await;
        let older = task(&world, 2, true).await;
        queued_ago(&world, newer, 3).await;
        let expected = queued_ago(&world, older, 6).await;
        standing(&world, newer, "in_progress", "medium", Some("2026-03-01")).await;
        standing(&world, older, "in_progress", "medium", Some("2026-03-01")).await;
        assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));
    }

    /// A world where the repository's runs are big and repo-less runs small:
    /// beside one live run only a small run fits.
    async fn big_and_small(world: &World) -> Capacity {
        for n in 10..13 {
            let issue = task(world, n, true).await;
            measured(
                world,
                issue,
                Some(world.repo),
                world.developer,
                (6_000_000_000, 1.0, 1_000),
            )
            .await;
            let scratch = task(world, n + 10, false).await;
            measured(
                world,
                scratch,
                None,
                world.developer,
                (100_000_000, 0.1, 1_000),
            )
            .await;
        }
        Capacity {
            idle_memory_bytes: Some(8 * GIB),
            idle_disk_bytes: Some(500 * GIB),
            ..beside_one(3 * GIB, 500 * GIB, 8.0)
        }
    }

    /// Done when 3.
    #[tokio::test]
    async fn a_to_do_run_is_held_while_started_work_waits() {
        let world = world("hold").await;
        let half = big_and_small(&world).await;
        let big = task(&world, 1, true).await;
        let small = task(&world, 2, false).await;
        let started = queued_ago(&world, big, 1).await;
        let fresh = queued_ago(&world, small, 0).await;
        standing(&world, big, "in_progress", "medium", None).await;
        standing(&world, small, "todo", "medium", None).await;
        // The small run would fit, but the task that is further along waits.
        assert_eq!(claimed_with(&world, half).await, None);
        let held = world.engine.run(fresh.id).await.unwrap();
        let reason = held.wait_reason.unwrap();
        assert!(
            reason.starts_with("held: KEP-1 is further along"),
            "{reason}"
        );
        let waiting = world.engine.run(started.id).await.unwrap();
        assert!(waiting
            .wait_reason
            .unwrap()
            .starts_with("Waiting for memory"));

        // A To do run waiting behind a To do run is not held that way: the
        // small run takes the gap.
        standing(&world, big, "todo", "medium", None).await;
        assert_eq!(claimed_with(&world, half).await, Some(fresh.id));
    }

    /// Done when 4.
    #[tokio::test]
    async fn a_run_that_waited_past_the_ageing_threshold_goes_first() {
        let world = world("ageing").await;
        let todo = task(&world, 1, true).await;
        let review = task(&world, 2, true).await;
        let aged = queued_ago(&world, todo, 61).await;
        queued_ago(&world, review, 2).await;
        standing(&world, todo, "todo", "low", None).await;
        standing(&world, review, "in_review", "urgent", Some("2026-01-01")).await;
        assert_eq!(claimed_with(&world, one_slot()).await, Some(aged.id));

        // Under the threshold the ranking still rules.
        let world = self::world("not-aged").await;
        let todo = task(&world, 1, true).await;
        let review = task(&world, 2, true).await;
        queued_ago(&world, todo, 50).await;
        let expected = queued_ago(&world, review, 2).await;
        standing(&world, todo, "todo", "low", None).await;
        standing(&world, review, "in_review", "low", None).await;
        assert_eq!(claimed_with(&world, one_slot()).await, Some(expected.id));
    }

    /// Done when 5, with a ranking that differs from the queue order: the
    /// top run is the newer, higher-priority one.
    #[tokio::test]
    async fn a_lower_ranked_small_run_starts_only_while_the_top_run_is_within_the_fairness_window()
    {
        let world = world("gap").await;
        let half = big_and_small(&world).await;
        let big = task(&world, 1, true).await;
        let small = task(&world, 2, false).await;
        let small_run = queued_ago(&world, small, 30).await;
        let top = queued_ago(&world, big, 5).await;
        standing(&world, big, "in_progress", "high", None).await;
        standing(&world, small, "in_progress", "low", None).await;
        assert_eq!(claimed_with(&world, half).await, Some(small_run.id));
        sqlx::query("update runs set status = 'queued', runner_id = null where id = ?")
            .bind(small_run.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();

        sqlx::query("update runs set created_at = ? where id = ?")
            .bind(Utc::now() - Duration::minutes(11))
            .bind(top.id)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        assert_eq!(claimed_with(&world, half).await, None);
        let held = world.engine.run(small_run.id).await.unwrap();
        assert!(
            held.wait_reason.unwrap().starts_with("behind KEP-1 ("),
            "the reason names the run it waits behind"
        );
    }

    /// Done when 6: the reason names the queue position past the first.
    #[tokio::test]
    async fn a_waiting_run_shows_its_place_in_the_queue() {
        let world = world("position").await;
        let first = task(&world, 1, true).await;
        let second = task(&world, 2, true).await;
        let a = queued_ago(&world, first, 6).await;
        let b = queued_ago(&world, second, 5).await;
        let none = beside_one(GIB, 500 * GIB, 8.0);
        assert_eq!(claimed_with(&world, none).await, None);
        let top = world.engine.run(a.id).await.unwrap().wait_reason.unwrap();
        assert!(top.starts_with("Waiting for memory"), "{top}");
        assert!(!top.contains("in the queue"), "{top}");
        let next = world.engine.run(b.id).await.unwrap().wait_reason.unwrap();
        assert!(next.ends_with("(#2 in the queue)"), "{next}");
    }

    /// Done when 8, server half: the claim carries a rank the runner orders by.
    #[tokio::test]
    async fn a_claim_sends_the_rank_of_its_run() {
        let world = world("rank-wire").await;
        let issue = task(&world, 1, true).await;
        queued_ago(&world, issue, 5).await;
        standing(&world, issue, "in_review", "high", Some("1970-01-11")).await;
        let (_, need) = world
            .engine
            .claim_run("r1", Some(one_slot()))
            .await
            .unwrap()
            .unwrap();
        let rank = serde_json::to_value(need).unwrap()["rank"].clone();
        assert_eq!(rank["tier"], 0);
        assert_eq!(rank["priority"], 1);
        assert_eq!(rank["dueDay"], 10);
        assert!(rank["queuedAtMs"].as_i64().unwrap() > 0);
    }

    /// Done when 6: say what the numbers mean.
    #[test]
    fn resource_reasons_say_what_free_means() {
        let gb = 1_000_000_000;
        let reported = |memory: u64, disk: u64| -> Capacity {
            serde_json::from_value(serde_json::json!({
                "memoryBytes": memory, "diskBytes": disk, "cpuCores": 4.0,
                "maxRuns": 4, "running": 1,
                "hostMemoryBytes": 2 * gb, "hostDiskBytes": 12 * gb,
                "memoryReserveBytes": gb, "diskReserveBytes": 10 * gb,
            }))
            .unwrap()
        };
        let capacity = reported(1_100_000_000, 0);
        assert_eq!(
            admit(&need(gb, 300_000_000, 1.0), &capacity, 1),
            Err("Waiting for disk: needs ~0.3 GB; 0.0 GB left after the 10.0 GB reserve and running builds (12.0 GB free on disk)".to_string())
        );
        let capacity = reported(100_000_000, 9 * gb);
        assert_eq!(
            admit(&need(3_200_000_000, gb, 1.0), &capacity, 1),
            Err("Waiting for memory: needs ~3.2 GB; 0.1 GB left after the 1.0 GB reserve and running builds (2.0 GB free memory)".to_string())
        );
    }
}
