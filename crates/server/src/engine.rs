//! Business rules: every mutation and every runner callback lands here, so the
//! state machine and the gate live in one place.

use crate::connectors::{Credential, Secrets};
use crate::db::{kill_process_group, sha256_hex, Db};
use crate::github::StoredApp;
use crate::model::ConnectorRow;
use crate::model::*;
use crate::push;
use crate::services::runs::RunMetrics;
pub use crate::services::runs::TurnResult;
use crate::services::RunService;
use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use hulahoop_core::{contract, diff};
use hulahoop_core::{IssueEvent, IssueStatus, RunFlag, RunStatus, StopKind};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

mod abandon;
mod answer_route;
mod comment_resume;
mod connectors;
mod diff_size;
mod empty_repo;
mod event_archive;
mod failed_turn;
mod fetch_history;
mod first_words;
mod gate;
mod housekeeping;
mod issues;
mod login_sync;
mod lumi_questions;
mod next_agent;
mod null_default;
mod onboarding;
mod pi_key;
mod ready;
mod returns;
mod rooms;
mod runner_api;
mod runs;
mod send_on;
mod stop_kind;
mod tool_folders;
mod turn_line;
mod turn_reading;
mod update_hold;

pub use crate::decision::STOP_THRESHOLD;
pub(crate) use answer_route::AnswerReading;
pub use comment_resume::CommentResumed;
use null_default::null_as_default;
pub use rooms::RoomState;
pub use send_on::SendOnOffer;
pub use turn_reading::StoppedTurn;
pub use update_hold::{Active, UpdateStatus};

use crate::capacity::Report;
use crate::decision;
use crate::decision::{Listed, TIMEOUT};
use crate::decisions::TurnReading;
use crate::failures::kind;
use crate::github;
use crate::models;
use crate::models::ListPrice;
use crate::pulls::{GithubCache, SyncSignal};
use crate::signin::Registry;
pub(crate) use failed_turn::Ended;
use hulahoop_core::pricing;
use hulahoop_core::pricing::Peak;
use hulahoop_core::release;
use hulahoop_core::usage;
use hulahoop_core::usage::Metrics;
pub use login_sync::LoginSync;
pub use pi_key::MissingProviderKey;
use std::env;
use std::path;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time;
use std::time::{Duration, Instant};
use tokio::fs;
use tokio::sync::broadcast;
use tokio::sync::broadcast::Sender;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{Notify, RwLock};
use tokio::{sync, task};

/// The provider's own refusal, when the adapter recorded one. pi reports a rejected
/// model as a transcript line and an exit code of 0, which is why this looks at the
/// text instead of the status.
fn adapter_failure(payload: &RunCompletion) -> Option<String> {
    let transcript = payload.transcript.as_deref().unwrap_or_default();
    let marker = "\"finalError\":\"";
    let start = transcript.rfind(marker)? + marker.len();
    let rest = &transcript[start..];
    let end = rest.find("\"}").or_else(|| rest.find('"'))?;
    let reason = rest[..end].trim();
    if reason.is_empty() {
        return None;
    }
    Some(reason.to_string())
}

/// The pinned note a turn that recorded no verdict and no question leaves on
/// its task. A decision model's sure reading is quoted as a suggestion.
fn waiting_note(
    agent: &str,
    reminded: bool,
    said_something: bool,
    reading: Option<&TurnReading>,
) -> String {
    let again = if reminded {
        ", and did not when asked once more"
    } else {
        ""
    };
    let shown = if said_something {
        format!("Its closing message is {agent}'s last message.")
    } else {
        "It left no closing message.".to_string()
    };
    let suggestion = reading
        .and_then(|reading| {
            let model = decision::short_name(&reading.model);
            match (reading.asks(), reading.finished()) {
                (Some((_, p)), _) => {
                    Some(format!(" {model} reads it as asking a person ({p:.2})."))
                }
                (None, Some((_, p))) => Some(format!(" {model} reads it as finished ({p:.2}).")),
                (None, None) => None,
            }
        })
        .unwrap_or_default();
    format!(
        "{agent} ended its turn without recording a verdict or a question{again}. {shown}{suggestion} Answer here to give it another turn with your answer, or move the task yourself."
    )
}

/// The sentence that names the GitHub app permission a job's error says is
/// missing, and what Hulahoop needs it for. `None` when the error names none.
fn missing_permission_note(error: &str) -> Option<String> {
    let needed = github::missing_permission(error)?;
    let mut serves = needed.serves.chars();
    let serves = match serves.next() {
        Some(first) => first.to_lowercase().chain(serves).collect::<String>(),
        None => String::new(),
    };
    Some(format!(
        "the GitHub app is missing the `{}` permission ({}: {}), which Hulahoop needs for {serves}. \
         Grant it in the app's settings on GitHub and accept the request on the installation.",
        needed.key, needed.name, needed.level
    ))
}

/// What a task says when a GitHub job of its failed. A failed pull request
/// always says why; a review or a check watch only when a permission is missing,
/// since a check timeout is not news.
fn failed_github_job_comment(kind: &str, error: &str) -> Option<String> {
    let note = missing_permission_note(error);
    match (kind, note) {
        ("open_pr", Some(note)) => Some(format!(
            "The pull request could not be opened: {note} The next approval or move into In review tries again.\n\nGitHub said: {error}"
        )),
        ("open_pr", None) => Some(format!("The pull request could not be opened: {error}")),
        ("review_pr", Some(note)) => Some(format!(
            "The review could not be posted: {note}\n\nGitHub said: {error}"
        )),
        ("watch_checks", Some(note)) => Some(format!(
            "The checks could not be read: {note}\n\nGitHub said: {error}"
        )),
        _ => None,
    }
}

/// A cleanup of a task that takes no more turns: merged, closed or cancelled.
pub const CLEANUP_FINISHED: &str = "finished";
/// A cleanup of the checkout a task left behind when it changed project.
pub const CLEANUP_MOVED: &str = "moved";
/// How long a cleanup waits after a run of its task was cancelled. The runner
/// learns of the cancel only when the agent dies, and still formats, diffs and
/// reports in the checkout after that.
pub(crate) const CLEANUP_AFTER_CANCEL_SECS: i64 = 5 * 60;

/// The priority ladder, highest first. A fixed set, so a board can sort by it
/// and a filter can name every value.
pub const PRIORITIES: [&str; 4] = ["urgent", "high", "medium", "low"];

/// The description a repository starts from: the code host's when it says
/// something, else the README's first line, as one line; "" when neither does.
pub fn description_seed(host: Option<&str>, readme: Option<&str>) -> String {
    let host = contract::one_line(host.unwrap_or_default());
    if host.is_empty() {
        contract::one_line(readme.unwrap_or_default())
    } else {
        host
    }
}

/// Read a priority someone typed. Absent means `medium`; `med` is how people
/// shorten it. Anything off the ladder is refused by name rather than stored,
/// because a priority nobody can sort by is noise on the board.
pub fn priority(value: Option<&str>) -> Result<&'static str> {
    let Some(value) = value.map(|v| v.trim().to_ascii_lowercase()) else {
        return Ok("medium");
    };
    let value = if value == "med" {
        "medium".into()
    } else {
        value
    };
    PRIORITIES
        .iter()
        .find(|known| **known == value)
        .copied()
        .ok_or_else(|| {
            anyhow!(
                "priority must be one of {}, not {value:?}",
                PRIORITIES.join(", ")
            )
        })
}

/// Read a due date. Blank clears it; anything else must be a calendar day in
/// `YYYY-MM-DD`, the one format every client and every sort agrees on.
pub fn due_date(value: &str) -> Result<Option<String>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map(|date| Some(date.format("%Y-%m-%d").to_string()))
        .map_err(|_| anyhow!("a due date is a calendar day like 2026-03-31, not {value:?}"))
}

pub struct Engine {
    pub db: Db,
    /// The GitHub API base this server talks to. Read from the environment once,
    /// and a field so a test can point one engine at its own fake GitHub without
    /// racing other tests over a process-wide variable.
    pub github_api: String,
    /// Where the decision model's API lives; a field for the same reason.
    pub decision_api: String,
    /// How long the decision model has to answer.
    pub decision_timeout: time::Duration,
    /// Where OpenCode Go publishes its models and their prices; empty reads
    /// nothing. A field so a test can point one engine at its own copy.
    pub opencode_models_url: String,
    /// The peak hours read from there, by model id, and when they were read.
    opencode_peaks: sync::Mutex<PeakHours>,
    /// Where OpenCode Go answers decision requests.
    pub opencode_decision_api: String,
    /// OpenCode Go's decision models as last listed, and when.
    pub(crate) opencode_decisions: sync::Mutex<Option<(Instant, Vec<Listed>)>>,
    /// The id of every run whose diff changed or that ended, for whoever is
    /// watching a run live; they read the diff itself from disk.
    pub(crate) diffs: Sender<Uuid>,
    /// Wakes the pull request sync early, and names the repositories it should
    /// look at when it does.
    pub(crate) pull_sync: SyncSignal,
    /// Installation tokens and rate limits, kept between calls to GitHub.
    pub(crate) github_cache: GithubCache,
    /// Held for the whole of a publish, so two presses make one tag.
    pub(crate) publishing: AsyncMutex<()>,
    /// The Pi binary a sign-in and the model list run: `HULAHOOP_PI_BIN`, else
    /// `pi` on `PATH`. A field so a test can hand one engine a fake Pi.
    pub pi_bin: PathBuf,
    /// The Claude Code binary the model list asks: `claude` on `PATH`. A field
    /// so a test can hand one engine a fake.
    pub claude_bin: PathBuf,
    /// OAuth sign-ins in progress, by id.
    pub signins: Registry,
    /// One lock per stored connector row, held while a login about to expire
    /// is refreshed, so two claims never spend the same refresh token.
    refresh_locks: Mutex<HashMap<Uuid, Arc<sync::Mutex<()>>>>,
    /// The capacity a runner sent with its last claim, for the Tasks page.
    pub(crate) runner_capacity: Mutex<Option<Report>>,
    /// Whether agents run inside the runner's sandbox. Process-level on purpose:
    /// it is set by `--agent-sandbox` / `HULAHOOP_AGENT_SANDBOX`, never over
    /// GraphQL, because the owner token is what a breakout would steal.
    pub agent_sandbox: bool,
    /// Runs whose events could not be archived (their folder cannot be
    /// written), skipped for the life of the process so they hold up nobody.
    archive_skips: Mutex<HashSet<Uuid>>,
    /// The release this server runs as, for an update to compare. A field so
    /// a test can name one.
    pub release: Option<String>,
    /// When the hold an update took on the queue ends. A claim holds the read
    /// side for its whole length and the hold takes the write side, so no run
    /// starts between the look at what is active and the hold.
    pub(crate) update_hold: RwLock<Option<DateTime<Utc>>>,
    /// Wakes every `ask_for_build_room` call that waits, when a claim grants
    /// room or a run ends; each reads its own run again.
    pub(crate) room_granted: Notify,
    /// The push relay's address; empty sends nothing. A field so a test can
    /// point one engine at its own fake relay.
    pub push_relay: String,
    /// What the push watcher saw at its last look at each workspace.
    pub(crate) push: push::State,
}

/// A stored OAuth login closer than this to expiring is refreshed before a run
/// is handed it, so the harness never refreshes a token another run shares.
const REFRESH_AHEAD_MS: i64 = 30 * 60 * 1000;
/// How long a central refresh may take before the run goes ahead without it.
const REFRESH_TIMEOUT: time::Duration = Duration::from_secs(60);

/// Now, in milliseconds since the epoch: the unit OAuth logins expire in.
fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// The Pi binary to run: `HULAHOOP_PI_BIN` when set, so a developer or a test
/// can stand one in, else `pi` from `PATH`.
pub fn pi_bin() -> PathBuf {
    env::var_os("HULAHOOP_PI_BIN")
        .filter(|bin| !bin.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("pi"))
}

impl Engine {
    pub fn new(db: Db) -> Self {
        let (diffs, _) = broadcast::channel(256);
        Self {
            db,
            github_api: hulahoop_core::github_api(),
            decision_api: decision::api_base(),
            decision_timeout: TIMEOUT,
            opencode_models_url: opencode_models_url(),
            opencode_peaks: AsyncMutex::default(),
            opencode_decision_api: decision::opencode_api_base(),
            opencode_decisions: AsyncMutex::default(),
            diffs,
            pull_sync: SyncSignal::default(),
            github_cache: GithubCache::default(),
            publishing: AsyncMutex::default(),
            pi_bin: pi_bin(),
            claude_bin: PathBuf::from("claude"),
            signins: Registry::default(),
            refresh_locks: Mutex::default(),
            runner_capacity: Mutex::default(),
            agent_sandbox: true,
            archive_skips: Mutex::default(),
            release: release::version(),
            update_hold: RwLock::default(),
            room_granted: Notify::new(),
            push_relay: push::relay_address(),
            push: push::State::default(),
        }
    }

    /// What a spec tells the runner about the sandbox: `"on"` or `"off"`.
    pub fn sandbox_mode(&self) -> &'static str {
        if self.agent_sandbox {
            "on"
        } else {
            "off"
        }
    }
}

/// Records a turn result for `run` as the `record_verdict` and
/// `ask_question` tools do: the only way a turn says how it ended.
#[cfg(test)]
pub(crate) async fn record_turn_result(
    engine: &Engine,
    run: Uuid,
    verdict: Option<&str>,
    question: Option<&str>,
) {
    RunService::new(&engine.db)
        .record_result(run, verdict, question)
        .await
        .unwrap();
}

#[cfg(test)]
async fn spent_tokens(artifact_dir: &path::Path, tail: Option<&str>) -> (i64, i64) {
    let usage = spent_metrics(artifact_dir, tail, Vec::new()).await;
    (usage.input_total(), usage.output)
}

/// The peak hours OpenCode Go publishes, as last read.
#[derive(Default)]
struct PeakHours {
    read_at: Option<Instant>,
    by_model: HashMap<String, Vec<Peak>>,
}

/// How long the published peak hours are believed before they are read again.
const PEAK_HOURS_FRESH_FOR: time::Duration = Duration::from_secs(6 * 60 * 60);

/// `HULAHOOP_OPENCODE_MODELS` moves it; a test engine reads nothing unless
/// the test says where.
fn opencode_models_url() -> String {
    if cfg!(test) {
        return String::new();
    }
    env::var("HULAHOOP_OPENCODE_MODELS")
        .unwrap_or_else(|_| "https://opencode.ai/inference/go/v1/models".to_string())
}

impl Engine {
    /// The hours at which `model` costs more than its list price. Only
    /// OpenCode Go publishes any; every other model has none. The list is
    /// public, read at most every few hours, and a read that fails leaves the
    /// last answer standing: a cost is then counted at list price, as before.
    pub(crate) async fn peak_hours(&self, model: &str) -> Vec<Peak> {
        let Some(id) = model.strip_prefix("opencode-go/") else {
            return Vec::new();
        };
        if self.opencode_models_url.is_empty() {
            return Vec::new();
        }
        let mut peaks = self.opencode_peaks.lock().await;
        let stale = peaks
            .read_at
            .is_none_or(|at| at.elapsed() >= PEAK_HOURS_FRESH_FOR);
        if stale {
            // Whatever happens, do not ask again on the very next run.
            peaks.read_at = Some(Instant::now());
            match read_peak_hours(&self.opencode_models_url).await {
                Ok(by_model) => peaks.by_model = by_model,
                Err(error) => {
                    tracing::warn!(%error, "could not read OpenCode Go's prices; costs are counted at list price");
                }
            }
        }
        peaks.by_model.get(id).cloned().unwrap_or_default()
    }

    /// What a run spent, read from its transcript, with a peak-hours price
    /// applied where the run's model has one.
    pub(crate) async fn run_usage(&self, run: &Run, tail: Option<&str>) -> Metrics {
        let peaks = self.peak_hours(&run.model).await;
        spent_metrics(Path::new(&run.artifact_dir), tail, peaks).await
    }
}

async fn read_peak_hours(url: &str) -> Result<HashMap<String, Vec<Peak>>> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    let listing: serde_json::Value = http
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut by_model = HashMap::new();
    for model in listing["data"].as_array().into_iter().flatten() {
        let (Some(id), Some(cost)) = (model["id"].as_str(), model.get("cost")) else {
            continue;
        };
        let peaks = pricing::peaks(cost);
        if !peaks.is_empty() {
            by_model.insert(id.to_string(), peaks);
        }
    }
    Ok(by_model)
}

/// The tokens a run's adapter reported into its `agent.jsonl`, summed over the
/// run's finished messages. The transcript the run already wrote holds the whole
/// stream, so a runner that could only send the tail is still counted from its
/// file; an `agent.jsonl` the runner opened but never filled falls back to that
/// tail. Every path that finishes a run reads through here, so a cancelled or
/// reaped run reports what it spent too.
async fn spent_metrics(artifact_dir: &path::Path, tail: Option<&str>, peaks: Vec<Peak>) -> Metrics {
    let written = fs::read_to_string(artifact_dir.join("agent.jsonl"))
        .await
        .unwrap_or_default();
    let stream = if written.trim().is_empty() {
        tail.unwrap_or_default().to_string()
    } else {
        written
    };
    task::spawn_blocking(move || {
        if peaks.is_empty() {
            usage::metrics(&stream)
        } else {
            usage::metrics_priced(&stream, &|_, at| pricing::factor_at(&peaks, at))
        }
    })
    .await
    .unwrap_or_default()
}

/// The model a harness reported, under the same name Hulahoop configures it by.
/// Pi reports `qwen3.8-flash` for `opencode-go/qwen3.8-flash`, Claude Code
/// `claude-sonnet-5-5` for `sonnet`; without the provider one model would be
/// counted under two names.
pub(crate) fn qualified_model(configured: &str, adapter: Option<&str>, reported: &str) -> String {
    if reported.contains('/') || reported == "mixed" {
        return reported.to_owned();
    }
    match configured.split_once('/') {
        Some((provider, _)) => format!("{provider}/{reported}"),
        None if adapter == Some("claude_code") => format!("anthropic/{reported}"),
        None => reported.to_owned(),
    }
}

/// An estimate that counts cached input, and one that could not.
const ESTIMATE_FROM_TOKENS: &str = "estimate_from_tokens";
const ESTIMATE_WITHOUT_CACHE: &str = "catalogue_estimate_excludes_cache";

/// What measured tokens cost at list price, and which kind of estimate it is.
/// `rates` are dollars per million fresh input and output tokens; `list`
/// supplies the cached-input rates when the catalogue publishes them. Most of
/// what an agent reads is cached input, so an estimate that leaves it out is
/// far too low, and says so in its name.
fn estimate(
    usage: &Metrics,
    rates: Option<(f64, f64)>,
    list: Option<ListPrice>,
) -> Option<(f64, &'static str)> {
    if !usage.measured {
        return None;
    }
    let (input, output) = rates?;
    let (read, written) = (
        usage.cache_read.unwrap_or(0),
        usage.cache_write.unwrap_or(0),
    );
    let fresh = usage.input as f64 * input + usage.output as f64 * output;
    let read_rate = list.and_then(|price| price.cache_read);
    let write_rate = list.and_then(|price| price.cache_write);
    // Every cached token that was counted has a price, or the estimate is
    // the partial kind.
    let priced = (read == 0 || read_rate.is_some()) && (written == 0 || write_rate.is_some());
    let cached =
        read as f64 * read_rate.unwrap_or(0.0) + written as f64 * write_rate.unwrap_or(0.0);
    let source = if priced {
        ESTIMATE_FROM_TOKENS
    } else {
        ESTIMATE_WITHOUT_CACHE
    };
    Some(((fresh + cached) / 1_000_000.0, source))
}

/// Where the cap's count starts: the last human override, or the beginning.
fn cap_cleared_since(issue: &Issue) -> String {
    issue
        .run_cap_cleared_at
        .map(|t| t.to_rfc3339())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string())
}

/// The sentence in the cap refusal that says which runs were left out and why;
/// empty when none were.
fn cap_excluded_note((cancelled, runner): (i64, i64)) -> String {
    let mut parts = Vec::new();
    if cancelled > 0 {
        parts.push(format!("{cancelled} cancelled by a person"));
    }
    if runner > 0 {
        parts.push(format!("{runner} lost to the runner or the server"));
    }
    if parts.is_empty() {
        return String::new();
    }
    format!(
        "{} more were not counted: {}. ",
        cancelled + runner,
        parts.join(", ")
    )
}

async fn persist_run_metrics(
    db: &Db,
    run: &Run,
    usage: &Metrics,
    stop: Option<StopKind>,
    error: Option<&str>,
) -> Result<()> {
    let actual_model = usage
        .actual_model
        .as_deref()
        .map(|reported| qualified_model(&run.model, run.adapter_snapshot.as_deref(), reported));
    // With no cost from the harness (a run cut off before its closing
    // summary), the tokens are priced at list. The prices are the ones the run
    // was queued with when it ran the model it was configured for; a run whose
    // harness names its own model (Claude Code's `sonnet`) is priced from the
    // catalogue entry of the model it reports.
    let ran_configured = actual_model
        .as_deref()
        .is_none_or(|actual| actual == run.model);
    let list = models::list_price(actual_model.as_deref().unwrap_or(&run.model));
    let rates = if ran_configured {
        run.price_in_per_million.zip(run.price_out_per_million)
    } else {
        None
    }
    .or(list.map(|price| (price.input, price.output)));
    let estimate = estimate(usage, rates, list);
    let estimated = estimate.map(|(cost, _)| cost);
    let never_started = run.started_at.is_none() && !usage.measured;
    let cost = if never_started {
        Some(0.0)
    } else {
        usage.reported_cost_usd.or(estimated)
    };
    let source = if never_started {
        Some("never_started")
    } else if usage.reported_cost_usd.is_some() {
        Some("reported")
    } else if let Some((_, source)) = estimate {
        Some(source)
    } else {
        None
    };
    let cash = if never_started {
        Some(0.0)
    } else {
        match run.billing_source.as_deref() {
            // Only an adapter-reported charge is actual API cash. Catalogue
            // estimates remain API-equivalent until the provider confirms them.
            Some("api") => usage.reported_cost_usd,
            Some("subscription") => Some(0.0),
            _ => None,
        }
    };
    let failure = kind::category(stop, error);
    RunService::new(db)
        .record_metrics(
            run.id,
            RunMetrics {
                tokens_in: usage.input_total(),
                tokens_out: usage.output,
                cache_read_tokens: usage.measured.then_some(usage.cache_read.unwrap_or(0)),
                cache_write_tokens: usage.measured.then_some(usage.cache_write.unwrap_or(0)),
                model_turns: usage.turns,
                tool_calls: usage.tool_calls,
                actual_model: actual_model.as_deref(),
                api_equivalent_usd: cost,
                actual_cost_usd: cash,
                cost_source: source,
                failure_category: failure,
            },
        )
        .await
}

/// The completion payload a runner posts. `diff` is the unified diff the runner
/// captured, because the server is the only process that writes artifacts.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RunCompletion {
    pub status: String,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
    /// Why the run stopped, a `StopKind` name. Kept as text so a name from a
    /// newer runner reads as none instead of refusing the whole report.
    #[serde(default)]
    pub stop_kind: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub diff: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub changed_paths: Vec<String>,
    #[serde(default)]
    pub commit: Option<String>,
    /// Legacy: what an old runner read out of the closing message. Honoured
    /// only for a run created before the cutover that recorded no result
    /// through the tools (see `Engine::legacy_marker_run`); a current runner
    /// never sends it.
    #[serde(default)]
    pub question: Option<String>,
    /// Legacy, as `question`.
    #[serde(default)]
    pub verdict: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub body: String,
    /// The runner asked the turn once more, in the same session, to make the
    /// tool call it owed.
    #[serde(default, deserialize_with = "null_as_default")]
    pub reminded: bool,
    /// The runner started the turn once more, in the same session, after its
    /// harness quit on an error.
    #[serde(default, deserialize_with = "null_as_default")]
    pub tried_again: bool,
    /// The harness's last ending was its own expired-session error, which
    /// the runner recognised from the harness's output.
    #[serde(default, deserialize_with = "null_as_default")]
    pub session_expired: bool,
    /// The text of `plan.md` the turn left in its artifact directory.
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub artifact_limit_hit: bool,
    /// The last lines the agent wrote, so a failure can quote the adapter instead of
    /// saying "it exited".
    #[serde(default)]
    pub transcript: Option<String>,
    /// Who the runner wrote into the commit. Reported so a run that fell back to
    /// the human's identity is visible instead of inferred.
    #[serde(default)]
    pub commit_name: Option<String>,
    #[serde(default)]
    pub commit_email: Option<String>,
    /// What the runner measured of the run's process group and checkout;
    /// absent when it could not tell.
    #[serde(default, rename = "peakMemoryBytes")]
    pub peak_memory_bytes: Option<i64>,
    #[serde(default, rename = "cpuCores")]
    pub cpu_cores: Option<f64>,
    #[serde(default, rename = "diskGrowthBytes")]
    pub disk_growth_bytes: Option<i64>,
    /// What the memory and cores were measured over: `tree` for everything
    /// the run started. Absent from a runner that measures the agent's own
    /// process group only, whose numbers are kept and not predicted from.
    #[serde(default, rename = "resourceScope")]
    pub resource_scope: Option<String>,
    /// The most memory one process of the run held, and the cores the run
    /// was allowed when its memory peaked.
    #[serde(default, rename = "peakProcessBytes")]
    pub peak_process_bytes: Option<i64>,
    #[serde(default, rename = "coresAllowed")]
    pub cores_allowed: Option<f64>,
    /// The sandbox the runner ran the turn in: its fingerprint, or `off`.
    #[serde(default)]
    pub sandbox: Option<String>,
    /// The files that define the repository's environment, as the runner's
    /// environment names them. A diff that changes one is flagged.
    #[serde(default, deserialize_with = "null_as_default")]
    pub environment_files: Vec<String>,
    /// The lines the uncut diff adds and removes, as the runner counted them.
    /// Absent from an older runner.
    #[serde(default)]
    pub additions: Option<i64>,
    #[serde(default)]
    pub deletions: Option<i64>,
}

/// Twelve characters of a revision, which is what a human reads in a comment.
/// The prompt files are embedded so a run never depends on the checkout's
/// contents, and the revision is a hash of exactly what was sent.
/// How much of a closing message is kept. Enough for a plan; small enough that a
/// runaway transcript cannot become the task's record.
const SUMMARY_CHARS: usize = 8_000;

#[cfg(test)]
mod tests;
