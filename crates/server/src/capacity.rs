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
mod tests;
