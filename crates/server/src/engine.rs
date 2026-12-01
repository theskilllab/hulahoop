//! Business rules: every mutation and every runner callback lands here, so the
//! state machine and the gate live in one place.

use crate::connectors::{Credential, Secrets};
use crate::db::{kill_process_group, sha256_hex, Db};
use crate::github::StoredApp;
use crate::model::ConnectorRow;
use crate::model::*;
use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use hulahoop_core::contract;
use hulahoop_core::diff;
use hulahoop_core::{IssueEvent, IssueStatus, RunFlag, RunStatus};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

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
    reading: Option<&crate::decisions::TurnReading>,
) -> String {
    let again = if reminded {
        ", and did not when asked once more"
    } else {
        ""
    };
    let shown = if said_something {
        "Its closing message is above."
    } else {
        "It left no closing message."
    };
    let suggestion = reading
        .and_then(|reading| {
            let model = crate::decision::short_name(&reading.model);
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
    let needed = crate::github::missing_permission(error)?;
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
const CLEANUP_AFTER_CANCEL_SECS: i64 = 5 * 60;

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
    pub decision_timeout: std::time::Duration,
    /// Where OpenCode Go publishes its models and their prices; empty reads
    /// nothing. A field so a test can point one engine at its own copy.
    pub opencode_models_url: String,
    /// The peak hours read from there, by model id, and when they were read.
    opencode_peaks: tokio::sync::Mutex<PeakHours>,
    /// Where OpenCode Go answers decision requests.
    pub opencode_decision_api: String,
    /// OpenCode Go's decision models as last listed, and when.
    pub(crate) opencode_decisions:
        tokio::sync::Mutex<Option<(std::time::Instant, Vec<crate::decision::Listed>)>>,
    /// The id of every run whose diff changed or that ended, for whoever is
    /// watching a run live; they read the diff itself from disk.
    pub(crate) diffs: tokio::sync::broadcast::Sender<Uuid>,
    /// Wakes the pull request sync early, and names the repositories it should
    /// look at when it does.
    pub(crate) pull_sync: crate::pulls::SyncSignal,
    /// Installation tokens and rate limits, kept between calls to GitHub.
    pub(crate) github_cache: crate::pulls::GithubCache,
    /// The Pi binary a sign-in and the model list run: `HULAHOOP_PI_BIN`, else
    /// `pi` on `PATH`. A field so a test can hand one engine a fake Pi.
    pub pi_bin: std::path::PathBuf,
    /// The Claude Code binary the model list asks: `claude` on `PATH`. A field
    /// so a test can hand one engine a fake.
    pub claude_bin: std::path::PathBuf,
    /// OAuth sign-ins in progress, by id.
    pub signins: crate::signin::Registry,
    /// One lock per stored connector row, held while a login about to expire
    /// is refreshed, so two claims never spend the same refresh token.
    refresh_locks: std::sync::Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
    /// The capacity a runner sent with its last claim, for the Tasks page.
    pub(crate) runner_capacity: std::sync::Mutex<Option<crate::capacity::Report>>,
    /// Whether agents run inside the runner's sandbox. Process-level on purpose:
    /// it is set by `--agent-sandbox` / `HULAHOOP_AGENT_SANDBOX`, never over
    /// GraphQL, because the owner token is what a breakout would steal.
    pub agent_sandbox: bool,
}

/// A stored OAuth login closer than this to expiring is refreshed before a run
/// is handed it, so the harness never refreshes a token another run shares.
const REFRESH_AHEAD_MS: i64 = 30 * 60 * 1000;
/// How long a central refresh may take before the run goes ahead without it.
const REFRESH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Now, in milliseconds since the epoch: the unit OAuth logins expire in.
fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// The Pi binary to run: `HULAHOOP_PI_BIN` when set, so a developer or a test
/// can stand one in, else `pi` from `PATH`.
pub fn pi_bin() -> std::path::PathBuf {
    std::env::var_os("HULAHOOP_PI_BIN")
        .filter(|bin| !bin.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("pi"))
}

impl Engine {
    pub fn new(db: Db) -> Self {
        let (diffs, _) = tokio::sync::broadcast::channel(256);
        Self {
            db,
            github_api: hulahoop_core::github_api(),
            decision_api: crate::decision::api_base(),
            decision_timeout: crate::decision::TIMEOUT,
            opencode_models_url: opencode_models_url(),
            opencode_peaks: tokio::sync::Mutex::default(),
            opencode_decision_api: crate::decision::opencode_api_base(),
            opencode_decisions: tokio::sync::Mutex::default(),
            diffs,
            pull_sync: crate::pulls::SyncSignal::default(),
            github_cache: crate::pulls::GithubCache::default(),
            pi_bin: pi_bin(),
            claude_bin: std::path::PathBuf::from("claude"),
            signins: crate::signin::Registry::default(),
            refresh_locks: std::sync::Mutex::default(),
            runner_capacity: std::sync::Mutex::default(),
            agent_sandbox: true,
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

    // ---------------------------------------------------------------- issues

    pub async fn issue(&self, id: Uuid) -> Result<Issue> {
        sqlx::query_as::<_, Issue>("select * from issues where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("issue {id} not found"))
    }

    pub async fn transition(&self, issue_id: Uuid, event: IssueEvent) -> Result<Issue> {
        self.transition_as(issue_id, event, None).await
    }

    /// [`Self::transition`] on behalf of a person, who is recorded on the move.
    pub async fn transition_as(
        &self,
        issue_id: Uuid,
        event: IssueEvent,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = self.issue(issue_id).await?;
        let from = issue.status_enum();
        let to = hulahoop_core::next(from, &event).map_err(|error| anyhow!(error))?;
        let now = Utc::now().to_rfc3339();

        let status_before = if to == IssueStatus::Blocked {
            Some(from.as_str().to_string())
        } else if from == IssueStatus::Blocked && to != IssueStatus::Blocked {
            None
        } else {
            issue.status_before_blocked.clone()
        };

        sqlx::query(
            "update issues set status = ?, status_before_blocked = ?, updated_at = ? where id = ?",
        )
        .bind(to.as_str())
        .bind(status_before)
        .bind(&now)
        .bind(issue_id)
        .execute(&self.db.pool)
        .await?;

        // A new status means a new round of turns; staying put (`Start`, a
        // self-move) keeps the queue, so the cap counts real turns instead of
        // being reset by every attempt.
        if from != to {
            let _ = self.reset_turns(issue_id, to).await;
            self.record_status_event(issue_id, from, to, actor).await?;
        }
        let issue = self.issue(issue_id).await?;
        self.retire_checkout_when_finished(&issue, from).await;
        // A run that failed or was cancelled leaves the task where it is, for a
        // person to decide: starting the next attempt here retried at once, and a
        // broken host (a full disk) burned a run every second.
        if matches!(event, IssueEvent::CancelRun) && from == to {
            return Ok(issue);
        }
        // Moving a task into a status an agent owns is the dispatch: nobody has
        // to press start, and nothing starts twice because the run table allows
        // one live run per issue.
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!("the workflow wants an agent here, but none could start: {error}"),
                    false,
                )
                .await;
        }
        self.issue(issue_id).await
    }

    /// Who moved a task where: the history a person reads, with the actor's name.
    /// A move the server makes itself has no actor.
    async fn record_status_event(
        &self,
        issue_id: Uuid,
        from: IssueStatus,
        to: IssueStatus,
        actor: Option<Uuid>,
    ) -> Result<()> {
        sqlx::query(
            "insert into issue_events (id, issue_id, kind, from_status, to_status, actor_id, created_at) \
             values (?, ?, 'status', ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(issue_id)
        .bind(from.as_str())
        .bind(to.as_str())
        .bind(actor)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// A task that just became Done or Cancelled takes no more turns, so its
    /// checkout goes: a runner job forgets the workspace in the mirror and
    /// deletes the directory, because the runner owns the checkouts. A task
    /// that is reopened before that job ran keeps its checkout. A failure to
    /// queue or drop the job costs disk space and nothing else, so it is
    /// logged, not raised into the move.
    async fn retire_checkout_when_finished(&self, issue: &Issue, from: IssueStatus) {
        let finished = issue.status_enum().is_terminal();
        if from.is_terminal() && !finished {
            if let Err(error) = self.keep_current_checkout(issue).await {
                tracing::warn!(issue = %issue.id, %error, "could not drop the checkout cleanup");
            }
            return;
        }
        if from.is_terminal() || !finished {
            return;
        }
        if let Err(error) = self.queue_cleanup(issue, CLEANUP_FINISHED).await {
            tracing::warn!(issue = %issue.id, %error, "could not queue the checkout cleanup");
        }
    }

    /// The checkout a task with a repository works in, and the project and
    /// repository that place it. A task with no repository works in scratch
    /// directories the runner removes itself.
    async fn task_checkout(
        &self,
        issue: &Issue,
    ) -> Result<Option<(Uuid, Uuid, std::path::PathBuf)>> {
        let Some(repo_id) = issue.repo_id else {
            return Ok(None);
        };
        let project_id = match issue.project_id {
            Some(id) => id,
            None => {
                sqlx::query_scalar::<_, Uuid>("select project_id from repos where id = ?")
                    .bind(repo_id)
                    .fetch_one(&self.db.pool)
                    .await?
            }
        };
        let checkout =
            contract::checkout_dir(&self.db.data_dir, &project_id.to_string(), &issue.id);
        Ok(Some((repo_id, project_id, checkout)))
    }

    /// Queue the job that deletes a task's checkout as `issue` places it.
    /// `reason` is [`CLEANUP_FINISHED`] for a task that takes no more turns, or
    /// [`CLEANUP_MOVED`] for the checkout a task left behind when it changed
    /// project. The runner derives the path from the ids again, so the payload
    /// cannot point it anywhere else.
    pub(crate) async fn queue_cleanup(&self, issue: &Issue, reason: &str) -> Result<Option<Uuid>> {
        let Some((repo_id, project_id, checkout)) = self.task_checkout(issue).await? else {
            return Ok(None);
        };
        let id = self
            .queue_job(
                repo_id,
                Some(issue.id),
                "cleanup",
                serde_json::json!({
                    "checkout": checkout,
                    "project_id": project_id,
                    "issue_id": issue.id,
                    "reason": reason,
                }),
            )
            .await?;
        Ok(Some(id))
    }

    /// Drops any queued cleanup of the checkout the task works in now: the
    /// task was reopened, or moved back to a project it left, and its next
    /// turn needs that checkout.
    pub(crate) async fn keep_current_checkout(&self, issue: &Issue) -> Result<()> {
        let Some((_, _, checkout)) = self.task_checkout(issue).await? else {
            return Ok(());
        };
        sqlx::query(
            "delete from runner_jobs where kind = 'cleanup' and status = 'queued'
               and issue_id = ? and json_extract(payload, '$.checkout') = ?",
        )
        .bind(issue.id)
        .bind(checkout.to_string_lossy().to_string())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Fill the turn queue for the status a task just entered.
    ///
    /// The document names the team; nothing starts until the queue exists, and the
    /// order in `Users:` *is* the order of turns.
    async fn reset_turns(&self, issue_id: Uuid, status: IssueStatus) -> Result<()> {
        let issue = self.issue(issue_id).await?;
        let agents = self.turn_agents(issue.workspace_id, status).await?;
        sqlx::query(
            "update issues set turn_queue = ?, turn_served = '[]', turns_used = 0 where id = ?",
        )
        .bind(serde_json::json!(agents).to_string())
        .bind(issue_id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Turn the queue so the agent behind `asking_run` is first, keeping the
    /// order of everyone else. An agent the status no longer names changes
    /// nothing: the document's order stands.
    async fn asker_takes_the_next_turn(&self, issue_id: Uuid, asking_run: Uuid) -> Result<()> {
        let asker: Option<(Uuid,)> = sqlx::query_as("select agent_id from runs where id = ?")
            .bind(asking_run)
            .fetch_optional(&self.db.pool)
            .await?;
        let Some((asker,)) = asker else {
            return Ok(());
        };
        let issue = self.issue(issue_id).await?;
        let mut queue: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        let mut place = None;
        for (index, name) in queue.iter().enumerate() {
            if self.agent_for_name(issue.workspace_id, Some(name)).await? == Some(asker) {
                place = Some(index);
                break;
            }
        }
        let Some(place) = place.filter(|place| *place > 0) else {
            return Ok(());
        };
        queue.rotate_left(place);
        sqlx::query("update issues set turn_queue = ? where id = ?")
            .bind(serde_json::json!(queue).to_string())
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The next agent owed a turn in this status, if any.
    ///
    /// The queue holds names because that is what the document says; service is
    /// recorded by id, because an agent's display name can be anything while the
    /// row that ran is unambiguous.
    /// A move a person makes, held to the document: only a status the current one
    /// declares is a move, so a stopped task has the exits its workflow names and
    /// nothing else.
    pub async fn move_declared(&self, issue_id: Uuid, target: IssueStatus) -> Result<Issue> {
        self.move_declared_as(issue_id, target, None).await
    }

    /// [`Self::move_declared`] on behalf of a person, who is recorded on the move.
    pub async fn move_declared_as(
        &self,
        issue_id: Uuid,
        target: IssueStatus,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = self.issue(issue_id).await?;
        let moves = self
            .workflow_moves(issue.workspace_id, issue.status_enum())
            .await?;
        if !moves.contains(&target) {
            let allowed = match moves.as_slice() {
                [] => "nothing".to_string(),
                moves => moves
                    .iter()
                    .map(|status| status.title())
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            bail!(
                "the document does not move `{}` to {}. It names {}.",
                issue.status_enum().title(),
                target.title(),
                allowed
            );
        }
        self.move_to_as(issue_id, target, actor).await
    }

    /// The newest head the issue published, whoever published it: the work a
    /// review judged stays the base of the turns that follow it.
    pub(crate) async fn newest_head(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, String>(
            "select head_bookmark from runs where issue_id = ? and head_bookmark is not null \
             order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The run under review: the one a status handed over when there is one,
    /// otherwise the newest finished run that published a head. A second turn in
    /// a status reads the work of the turn before it, which is the point of a team
    /// in a column.
    ///
    /// A task with no repository publishes no heads, so its work is the newest
    /// finished turn other than the one doing the judging (`judging`).
    pub async fn run_under_review(
        &self,
        issue: &crate::model::Issue,
        judging: Option<Uuid>,
    ) -> Result<Uuid> {
        if let Some(id) = issue.current_run_id.filter(|id| Some(*id) != judging) {
            return Ok(id);
        }
        let query = if issue.repo_id.is_some() {
            "select id from runs
              where issue_id = ? and status = 'succeeded'
                and head_bookmark is not null and id is not ?
              order by created_at desc limit 1"
        } else {
            "select id from runs
              where issue_id = ? and status = 'succeeded' and id is not ?
              order by created_at desc limit 1"
        };
        sqlx::query_scalar::<_, Uuid>(query)
            .bind(issue.id)
            .bind(judging)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("there is no finished run on this issue to review yet"))
    }

    pub(crate) async fn next_turn_agent(&self, issue: &Issue) -> Result<Option<String>> {
        let queue: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        let served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
        if queue.is_empty() {
            // A task that predates the queue still gets one turn from the document.
            if served.is_empty() {
                return self
                    .workflow_agent(issue.workspace_id, issue.status_enum())
                    .await;
            }
            return Ok(None);
        }
        for name in queue {
            let id = self
                .agent_for_name(issue.workspace_id, Some(&name))
                .await?
                .map(|id| id.to_string());
            match id {
                Some(id) if served.contains(&id) => continue,
                Some(_) => return Ok(Some(name)),
                // A name nobody answers to cannot take a turn.
                None => continue,
            }
        }
        Ok(None)
    }

    /// Record that an agent has had its turn in the current status.
    async fn mark_served(&self, issue: &Issue, agent_id: Uuid) -> Result<()> {
        let mut served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
        let id = agent_id.to_string();
        if !served.contains(&id) {
            served.push(id);
        }
        sqlx::query("update issues set turn_served = ? where id = ?")
            .bind(serde_json::json!(served).to_string())
            .bind(issue.id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Move a task to a status by name.
    ///
    /// The state machine only knows the shapes it was born with; a workflow is
    /// what decides where a task goes next. Everything a transition does besides
    /// the shape — clearing a block, dispatching whoever owns the new status —
    /// happens here too, because the workflow is the source of truth.
    pub async fn move_to(&self, issue_id: Uuid, target: IssueStatus) -> Result<Issue> {
        self.move_to_as(issue_id, target, None).await
    }

    async fn move_to_as(
        &self,
        issue_id: Uuid,
        target: IssueStatus,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue_before = self.issue(issue_id).await?;
        if issue_before.status_enum() == target {
            return Ok(issue_before);
        }
        // A task that goes to Blocked remembers where it was, whoever moved it:
        // answering the block is what sends it back there.
        let status_before = (target == IssueStatus::Blocked)
            .then(|| issue_before.status_enum().as_str().to_string());
        sqlx::query(
            "update issues set status = ?, status_before_blocked = ?, updated_at = ? where id = ?",
        )
        .bind(target.as_str())
        .bind(status_before)
        .bind(Utc::now().to_rfc3339())
        .bind(issue_id)
        .execute(&self.db.pool)
        .await?;

        let _ = self.reset_turns(issue_id, target).await;
        self.record_status_event(issue_id, issue_before.status_enum(), target, actor)
            .await?;
        // Back where its repository was chosen, before anything was written
        // there, a task chooses again.
        let issue = self.issue(issue_id).await?;
        if let Err(error) = self.reopen_repository_choice(&issue, target).await {
            tracing::warn!(issue = %issue_id, %error, "could not give the repository choice back");
        }
        let issue = self.issue(issue_id).await?;
        self.retire_checkout_when_finished(&issue, issue_before.status_enum())
            .await;
        // In review is where a person reads the work, and they read it on the
        // pull request, whoever made the move: an agent's handover or a person.
        if target == IssueStatus::InReview {
            if let Err(error) = self.ensure_pull_request(&issue).await {
                let _ = self
                    .comment(
                        issue_id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &format!("the pull request could not be opened: {error}"),
                        false,
                    )
                    .await;
            }
        }
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!("the workflow wants an agent here, but none could start: {error}"),
                    false,
                )
                .await;
        }
        self.issue(issue_id).await
    }

    /// What a run on this status *is*, for the record: a review, or work.
    ///
    /// It no longer decides who may run — the workflow names the agent. It only
    /// tells the engine which shape of completion to expect, because a review
    /// writes a verdict and work opens a pull request.
    /// Start a run when the workflow says an agent owns this status, and only
    /// while the task can still move: a blocked task waits for a person, and a
    /// finished one is done. A section that names an agent in either place would
    /// otherwise start turns on a task nobody can advance.
    pub(crate) async fn dispatch_if_agent_owns(&self, issue: &Issue) -> Result<()> {
        let status = issue.status_enum();
        if status == IssueStatus::Blocked || status.is_terminal() {
            return Ok(());
        }
        let workspace = issue.workspace_id;
        if self.workflow_owner(workspace, issue.status_enum()).await?
            != hulahoop_core::workflow::Owner::Agent
        {
            return Ok(());
        }
        // One live run per issue, and no second reviewer pass for a head that
        // already has a verdict.
        let live: Option<(Uuid,)> = sqlx::query_as(
            "select id from runs where issue_id = ? and status in ('queued', 'running')",
        )
        .bind(issue.id)
        .fetch_optional(&self.db.pool)
        .await?;
        if live.is_some() {
            return Ok(());
        }
        // Who serves the turn is the workflow's decision, and only that: what the
        // turn turns out to be is read from what it does, not from who did it.
        let named = self.next_turn_agent(issue).await?;
        let agent = self.agent_for_name(workspace, named.as_deref()).await?;
        // A head that already carries a verdict is not judged twice: the agent
        // who judged it has nothing to add until the work changes. Anyone else
        // still takes the turn, so a rework asked for after an approval (a
        // person's "request changes") reaches the agent who does the work.
        // With nobody named, there is no telling who would judge, so any verdict
        // on the head holds the turn as before.
        if let Some(head) = issue.current_run_id {
            let reviewed: Option<(Uuid,)> = sqlx::query_as(
                "select reviews.id from reviews join runs on runs.id = reviews.reviewer_run_id
                  where reviews.reviewed_run_id = ? and (? is null or runs.agent_id = ?) limit 1",
            )
            .bind(head)
            .bind(agent)
            .bind(agent)
            .fetch_optional(&self.db.pool)
            .await?;
            if reviewed.is_some() {
                return Ok(());
            }
        }
        // A status that keeps passing the turn around gets fenced: the cap is in
        // the document (`Turns:`), and hitting it is a question for a person.
        let cap = self.turn_cap(workspace, issue.status_enum()).await?;
        if issue.turns_used >= cap {
            let _ = self
                .comment(
                    issue.id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!(
                        "`{}` has taken {used} turns, which is the limit this workflow sets (`Turns: {cap}`). Somebody has to look at it.",
                        issue.status_enum().title(),
                        used = issue.turns_used
                    ),
                    // Pinned, so the blocked task shows why it stopped instead
                    // of waiting on a question nobody asked.
                    true,
                )
                .await;
            self.move_to(issue.id, IssueStatus::Blocked).await?;
            return Ok(());
        }
        self.notice_rounds(issue, cap).await?;
        // A queue where everybody has served is the workflow's answer, so an
        // automatic turn stays quiet instead of handing the work to whoever
        // happens to be bound to the project.
        let queued: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        if !queued.is_empty() && agent.is_none() {
            return Ok(());
        }

        // The parent is the turn this one answers: that is where the message
        // the next agent has to read lives.
        let parent = self.turn_to_answer(issue, agent).await?;
        // The turn is spent with the run that takes it, in one write: a start
        // the server refused (no preflight yet, the run cap) costs the task
        // nothing, and a run that fails at once refunds a turn already spent.
        self.start_run_spending(issue.id, agent, parent, true)
            .await?;
        Ok(())
    }

    /// Say on the task, once, that a status has passed between the same two
    /// agents for the configured rounds. Only counts: whether the findings are
    /// the same is for the agents and the people reading to say.
    async fn notice_rounds(&self, issue: &Issue, cap: i64) -> Result<()> {
        let rounds = self
            .round_cap(issue.workspace_id, issue.status_enum())
            .await?;
        if issue.turns_used != rounds * 2 || issue.turns_used >= cap {
            return Ok(());
        }
        let names: Vec<(String,)> = sqlx::query_as(
            "select agents.name from runs join agents on agents.id = runs.agent_id
              where runs.issue_id = ? and runs.status in ('succeeded', 'failed', 'cancelled', 'timed_out')
              order by runs.created_at desc limit 2",
        )
        .bind(issue.id)
        .fetch_all(&self.db.pool)
        .await?;
        let [(latest,), (before,)] = names.as_slice() else {
            return Ok(());
        };
        if latest == before {
            return Ok(());
        }
        let unit = if rounds == 1 { "round" } else { "rounds" };
        let body = format!(
            "`{}` has passed between {before} and {latest} for {rounds} {unit} (`Rounds: {rounds}`). If the same finding keeps coming back, ask a person with a question instead of repeating it.",
            issue.status_enum().title(),
        );
        // A start that is refused spends no turn, so the next dispatch meets the
        // same count: the notice is posted once per wording, not once per sweep.
        let said: Option<(Uuid,)> = sqlx::query_as(
            "select id from comments where issue_id = ? and author_type = 'server' and body = ? limit 1",
        )
        .bind(issue.id)
        .bind(&body)
        .fetch_optional(&self.db.pool)
        .await?;
        if said.is_some() {
            return Ok(());
        }
        let _ = self
            .comment(
                issue.id,
                hulahoop_core::AuthorType::Server,
                None,
                &body,
                false,
            )
            .await;
        Ok(())
    }

    /// Start the tasks that were waiting for this agent's probe.
    pub async fn retry_owed_turns(&self, repo_id: Uuid, agent_id: Uuid) -> Result<()> {
        let rows: Vec<(Uuid,)> = sqlx::query_as(
            "select id from issues where repo_id = ? and status not in ('backlog', 'blocked', 'done', 'in_review')",
        )
        .bind(repo_id)
        .fetch_all(&self.db.pool)
        .await?;
        for (issue_id,) in rows {
            let issue = match self.issue(issue_id).await {
                Ok(issue) => issue,
                Err(_) => continue,
            };
            // Only a task whose next turn belongs to this agent: a probe passing
            // must not push somebody else's task forward.
            let named = match self.next_turn_agent(&issue).await {
                Ok(named) => named,
                Err(_) => continue,
            };
            let owed = match self
                .agent_for_name(issue.workspace_id, named.as_deref())
                .await
            {
                Ok(owed) => owed,
                Err(_) => continue,
            };
            match owed {
                Some(id) if id == agent_id => {
                    let _ = Box::pin(self.dispatch_if_agent_owns(&issue)).await;
                }
                // `Any agent` means the project's binding, which may be this one.
                None => {
                    let _ = Box::pin(self.dispatch_if_agent_owns(&issue)).await;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Record a run the server could not finish, mark it failed, and refund its turn.
    pub async fn finish_server_error(
        &self,
        issue_id: Uuid,
        agent_id: Uuid,
        error: &str,
        run_id: Uuid,
    ) -> Result<()> {
        let message = format!("the server could not finish this run: {error}");
        let run = self.run(run_id).await?;
        let usage = self.run_usage(&run, None).await;
        sqlx::query("update runs set status = 'failed', error = ?, finished_at = ? where id = ?")
            .bind(&message)
            .bind(crate::db::now_rfc3339())
            .bind(run_id)
            .execute(&self.db.pool)
            .await?;
        persist_run_metrics(&self.db, &run, &usage, Some(&message)).await?;
        self.publish_diff(run_id);
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!("{message}\n\nThe turn was given back, so this did not cost the task one of its turns."),
            false,
        )
        .await?;
        self.refund_turn(issue_id, agent_id).await;
        Ok(())
    }

    /// Give a turn back.
    ///
    /// A turn is spent when a run is dispatched. If the server then fails while
    /// finishing that run — a rule that does not hold for this workflow, a column
    /// that is null where a value was assumed — the agent never got to act, so
    /// the turn it spent has to return, or a cap of six becomes a cap of five.
    ///
    /// Only the count returns: `turn_served` is a non-null JSON list, and
    /// setting it to null (as this once did) failed the whole update, so no
    /// turn ever came back.
    pub async fn refund_turn(&self, issue_id: Uuid, agent_id: Uuid) {
        if let Err(error) =
            sqlx::query("update issues set turns_used = max(0, turns_used - 1) where id = ?")
                .bind(issue_id)
                .execute(&self.db.pool)
                .await
        {
            tracing::warn!(%issue_id, %agent_id, %error, "could not give a turn back");
        }
    }

    /// Queue a probe for this agent against every repository in its workspace.
    ///
    /// A probe answers "can this command line start in this repo", so it belongs
    /// to the moment a command line changes, not to the moment work arrives: an
    /// agent saved with a working harness should never make a task wait on one.
    pub async fn probe_everywhere(&self, agent_id: Uuid) -> Result<usize> {
        let agent = self.agent(agent_id).await?;
        sqlx::query("delete from agent_preflight where agent_id = ?")
            .bind(agent_id)
            .execute(&self.db.pool)
            .await?;
        let repos: Vec<(Uuid,)> = sqlx::query_as(
            "select r.id from repos r join projects p on p.id = r.project_id where p.workspace_id = ?",
        )
        .bind(agent.workspace_id)
        .fetch_all(&self.db.pool)
        .await?;
        for (repo_id,) in &repos {
            let existing: Option<(Uuid,)> = sqlx::query_as(
                "select id from runner_jobs where repo_id = ? and kind = 'preflight' and status in ('queued', 'running') and json_extract(payload, '$.agent_id') = ?",
            )
            .bind(repo_id)
            .bind(agent_id.to_string())
            .fetch_optional(&self.db.pool)
            .await?;
            if existing.is_none() {
                self.queue_job(
                    *repo_id,
                    None,
                    "preflight",
                    serde_json::json!({
                        "agent_id": agent_id,
                        "adapter": agent.adapter,
                        "model": agent.model,
                    }),
                )
                .await?;
            }
        }
        Ok(repos.len())
    }

    /// The run whose message the next turn has to read.
    ///
    /// While the newest review of the task's head asks for changes, that review
    /// is it, whatever happened since: a rework that was cut short, or a turn
    /// that changed nothing and left the task for a person, did not answer it.
    /// The reviewer's own next turn is the exception, since it wrote it.
    /// Otherwise it is the last turn that was finished, whoever took it.
    async fn turn_to_answer(&self, issue: &Issue, agent: Option<Uuid>) -> Result<Option<Uuid>> {
        if let Some(head) = issue.current_run_id {
            let newest: Option<(String, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
                "select reviews.verdict, reviews.reviewer_run_id, runs.agent_id
                   from reviews left join runs on runs.id = reviews.reviewer_run_id
                  where reviews.reviewed_run_id = ?
                  order by reviews.created_at desc limit 1",
            )
            .bind(head)
            .fetch_optional(&self.db.pool)
            .await?;
            if let Some((verdict, Some(review), reviewer)) = newest {
                if verdict == "changes_requested" && reviewer != agent {
                    return Ok(Some(review));
                }
            }
        }
        self.last_handover_run(issue.id).await
    }

    /// The newest run on this task that finished its turn and so handed
    /// something over: a message, a review, a head.
    ///
    /// A run that failed, timed out or was cancelled is passed over. It was cut
    /// short, by the host or by a person, and has nothing for the next agent to
    /// read; the turn it was answering is still the one to answer.
    pub async fn last_handover_run(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "select id from runs where issue_id = ? and status = 'succeeded' order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(row.map(|(id,)| id))
    }

    /// Resolve the workflow's `Agent:` value to a concrete agent: a name in the
    /// workspace wins, `any` and an empty value fall back to the project binding.
    pub(crate) async fn agent_for_name(
        &self,
        workspace_id: Uuid,
        name: Option<&str>,
    ) -> Result<Option<Uuid>> {
        if let Some(name) = name.map(|name| name.trim().trim_start_matches('@')) {
            if !name.eq_ignore_ascii_case("any") {
                // `@TestAuthor`, `test author` and `TestAuthor` are the same
                // person; spaces and the `@` are how people write, not identity.
                let found: Option<(Uuid,)> = sqlx::query_as(
                    "select id from agents where workspace_id = ? and lower(replace(name, ' ', '')) = lower(replace(?, ' ', '')) limit 1",
                )
                .bind(workspace_id)
                .bind(name)
                .fetch_optional(&self.db.pool)
                .await?;
                if let Some((id,)) = found {
                    return Ok(Some(id));
                }
            }
        }
        Ok(None)
    }

    pub async fn comment(
        &self,
        issue_id: Uuid,
        author: hulahoop_core::AuthorType,
        author_id: Option<&str>,
        body: &str,
        pinned: bool,
    ) -> Result<Uuid> {
        self.comment_on_run(issue_id, author, author_id, body, pinned, None)
            .await
    }

    /// A comment that came out of a run: the run's summary, its question, a
    /// reviewer's rejection, the pull request it opened. Linking the run lets a
    /// reader jump from what was said to the transcript that said it.
    pub async fn comment_on_run(
        &self,
        issue_id: Uuid,
        author: hulahoop_core::AuthorType,
        author_id: Option<&str>,
        body: &str,
        pinned: bool,
        run_id: Option<Uuid>,
    ) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query("insert into comments (id, issue_id, author_type, author_id, body, pinned, run_id, created_at) values (?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(id)
            .bind(issue_id)
            .bind(author.as_str())
            .bind(author_id)
            .bind(body)
            .bind(pinned)
            .bind(run_id)
            .bind(crate::db::now_rfc3339())
            .execute(&self.db.pool)
            .await?;
        if pinned {
            sqlx::query("update issues set pinned_comment_id = ? where id = ?")
                .bind(id)
                .bind(issue_id)
                .execute(&self.db.pool)
                .await?;
        }
        Ok(id)
    }

    /// A person sends the work back: what they asked for becomes a comment the
    /// Developer reads, and the task returns to In progress so it is reworked.
    /// The same path serves the task screen and a pull request review.
    pub async fn request_changes(&self, issue_id: Uuid, body: &str) -> Result<Issue> {
        self.request_changes_as(issue_id, body, None).await
    }

    /// [`Self::request_changes`] on behalf of a person, who is named on the
    /// comment and recorded on the move.
    pub async fn request_changes_as(
        &self,
        issue_id: Uuid,
        body: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Human,
            actor.map(|id| id.to_string()).as_deref(),
            body,
            false,
        )
        .await?;
        self.transition_as(issue_id, IssueEvent::RequestChanges, actor)
            .await
    }

    // ----------------------------------------------------------- connectors

    /// Every provider the screen offers, stored or not. "Available" and
    /// "connected" are two different answers, and only a complete list shows both.
    pub const ENTRIES: [crate::connectors::Entry; 7] = crate::connectors::ENTRIES;

    pub(crate) fn vault(&self) -> Result<crate::vault::Vault> {
        crate::vault::Vault::open(&self.db.data_dir)
    }

    async fn connector_row(&self, provider: &str, kind: &str) -> Result<Option<ConnectorRow>> {
        Ok(sqlx::query_as::<_, ConnectorRow>(
            "select * from connectors where provider = ? and kind = ?",
        )
        .bind(provider)
        .bind(kind)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// One field out of the stored payload. Each field is sealed on its own, so
    /// reading the app id never requires opening the private key.
    pub(crate) fn open_field(
        vault: &crate::vault::Vault,
        payload: &str,
        field: &str,
    ) -> Option<String> {
        let sealed = Self::payload_field(payload, field)?;
        vault.open_string(&sealed).ok()
    }

    /// One sealed field out of a stored payload. Payloads written before the envelope
    /// was JSON look like `{"app_id":v1:…,"private_key":v1:…}`, with the ciphertexts
    /// unquoted; a GitHub app stored then is still worth reading, and asking the user
    /// to paste a working key again because of a formatting change is a bad trade.
    fn payload_field(payload: &str, field: &str) -> Option<String> {
        if let Ok(map) = serde_json::from_str::<serde_json::Value>(payload) {
            return map.get(field)?.as_str().map(str::to_string);
        }
        let head = format!("\"{field}\":");
        let start = payload.find(&head)? + head.len();
        let rest = &payload[start..];
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        let value = rest[..end].trim().trim_matches('"');
        if value.is_empty() {
            return None;
        }
        Some(value.to_string())
    }

    fn sealed_payload(fields: &[(&str, String)]) -> String {
        let mut map = serde_json::Map::new();
        for (name, value) in fields {
            map.insert(
                (*name).to_string(),
                serde_json::Value::String(value.clone()),
            );
        }
        serde_json::Value::Object(map).to_string()
    }

    /// The stored app's credentials, or `None` when nothing is stored or the
    /// vault cannot open what is stored. An unreadable credential is a reason to
    /// refuse work, not a reason to guess.
    pub(crate) async fn stored_app(&self, provider: &str, kind: &str) -> Result<Option<StoredApp>> {
        let Some(row) = self.connector_row(provider, kind).await? else {
            return Ok(None);
        };
        let vault = self.vault()?;
        let (Some(app_id), Some(private_key)) = (
            Self::open_field(&vault, &row.secret_ciphertext, "app_id"),
            Self::open_field(&vault, &row.secret_ciphertext, "private_key"),
        ) else {
            return Ok(None);
        };
        Ok(Some(StoredApp {
            app_id,
            private_key,
            slug: row.label,
            updated_at: row.updated_at,
        }))
    }

    /// Every secret field of one entry's row, opened. `None` when the entry has
    /// no row.
    pub(crate) async fn secrets(
        &self,
        entry: &crate::connectors::Entry,
    ) -> Result<Option<Secrets>> {
        let Some(row) = self.connector_row(entry.provider, entry.kind).await? else {
            return Ok(None);
        };
        let vault = self.vault()?;
        let open = |field| Self::open_field(&vault, &row.secret_ciphertext, field);
        Ok(Some(Secrets {
            row: row.id,
            secret: open("secret"),
            token: open("token"),
            contents: open("contents"),
            oauth: open("oauth"),
        }))
    }

    /// What a run of this adapter authenticates with: a key in the environment, or
    /// a login file. `connector` is the entry the agent chose, which matters where
    /// a harness offers more than one; an empty one takes whatever is connected,
    /// subscription first. A Pi run also needs its `model`, because the model's
    /// provider decides which entry can serve it.
    pub async fn agent_credential(
        &self,
        adapter: hulahoop_core::Adapter,
        connector: Option<&str>,
        model: Option<&str>,
    ) -> Result<Credential> {
        let chosen = connector
            .filter(|id| !id.is_empty())
            .and_then(crate::connectors::entry)
            .filter(|entry| {
                crate::connectors::for_adapter(adapter)
                    .iter()
                    .any(|offered| offered.id == entry.id)
            });
        match adapter {
            hulahoop_core::Adapter::Pi => self.pi_credential(chosen, model).await,
            _ => self.claude_code_credential(adapter, chosen).await,
        }
    }

    /// Claude Code takes the chosen entry or, with none, the first connected one.
    async fn claude_code_credential(
        &self,
        adapter: hulahoop_core::Adapter,
        chosen: Option<&'static crate::connectors::Entry>,
    ) -> Result<Credential> {
        let candidates = match chosen {
            Some(entry) => vec![entry],
            None => crate::connectors::for_adapter(adapter),
        };
        for entry in candidates {
            let Some(secrets) = self.fresh_secrets(entry).await? else {
                continue;
            };
            let credential = crate::connectors::claude_code_credential(entry, &secrets);
            if !credential.is_empty() {
                return Ok(credential);
            }
        }
        Ok(Credential::default())
    }

    /// Pi's precedence while both paths exist: the agent's choice when it serves
    /// the model's provider, then that provider's own entries, then the stored Pi
    /// login, then nothing — which leaves the run on the host login. A choice
    /// that cannot serve the model (a Claude key for an OpenCode model) is
    /// ignored rather than failing the run, and so is a chosen entry that is not
    /// connected: the provider's other entries are the next best answer.
    async fn pi_credential(
        &self,
        chosen: Option<&'static crate::connectors::Entry>,
        model: Option<&str>,
    ) -> Result<Credential> {
        let pi_login = crate::connectors::entry(crate::connectors::PI);
        if let Some(entry) = chosen.filter(|entry| entry.provider == crate::connectors::PI) {
            return self.pi_login_credential(entry).await;
        }
        let provider = model.and_then(crate::connectors::pi_provider_of);
        let mut candidates: Vec<&'static crate::connectors::Entry> = chosen
            .filter(|entry| entry.pi_provider.is_some() && entry.pi_provider == provider)
            .into_iter()
            .collect();
        if let Some(provider) = provider {
            candidates.extend(crate::connectors::for_pi_provider(provider));
        }
        for entry in candidates {
            let Some(secrets) = self.fresh_secrets(entry).await? else {
                continue;
            };
            let credential = crate::connectors::pi_credential(entry, &secrets);
            if !credential.is_empty() {
                return Ok(credential);
            }
        }
        match pi_login {
            Some(entry) => self.pi_login_credential(entry).await,
            None => Ok(Credential::default()),
        }
    }

    /// A row's secrets, with its OAuth login refreshed first when it is about
    /// to expire. Pi and Claude Code refresh an expired token themselves, and
    /// providers rotate the refresh token on every use, so two runs (or the Lumi
    /// lane beside a run) refreshing the same login would spend one refresh
    /// token twice and lose the login. Refreshing here, one claim at a time per
    /// row, hands every run a token with at least half an hour left. A refresh
    /// that fails leaves the run on the stored login, as before.
    async fn fresh_secrets(
        &self,
        entry: &'static crate::connectors::Entry,
    ) -> Result<Option<Secrets>> {
        let Some(secrets) = self.secrets(entry).await? else {
            return Ok(None);
        };
        let Some(key) = entry.pi_provider else {
            return Ok(Some(secrets));
        };
        if secrets.refreshing_entry().is_none() {
            return Ok(Some(secrets));
        }
        let lock = {
            let mut locks = self
                .refresh_locks
                .lock()
                .map_err(|_| anyhow!("refresh locks poisoned"))?;
            locks.entry(secrets.row).or_default().clone()
        };
        let _turn = lock.lock().await;
        // Another claim may have refreshed this login while this one waited.
        let Some(secrets) = self.secrets(entry).await? else {
            return Ok(None);
        };
        let Some(login) = secrets.refreshing_entry() else {
            return Ok(Some(secrets));
        };
        let expires = hulahoop_core::credential::oauth_expires(&login);
        if expires.is_some_and(|expires| expires > now_ms() + REFRESH_AHEAD_MS) {
            return Ok(Some(secrets));
        }
        match self.refresh_centrally(entry, key, &secrets, &login).await {
            Ok(true) => self.secrets(entry).await,
            Ok(false) => Ok(Some(secrets)),
            Err(error) => {
                // The error names a step, never the login: nothing from Pi's
                // output or the file is put in it.
                tracing::warn!(connector = entry.id, %error, "could not refresh a login before a run; the run gets the stored one");
                Ok(Some(secrets))
            }
        }
    }

    /// Refresh one login with `pi auth print-bearer-token`, in a private home
    /// holding only that login, and store what Pi wrote back. The token Pi
    /// prints is discarded unread. Whether a newer login was stored.
    async fn refresh_centrally(
        &self,
        entry: &'static crate::connectors::Entry,
        key: &str,
        secrets: &Secrets,
        login: &serde_json::Value,
    ) -> Result<bool> {
        let home = crate::signin::private_home(&self.db.data_dir, "refresh")?;
        let refreshed = self.run_refresh(&home, key, login).await;
        let _ = std::fs::remove_dir_all(&home);
        let refreshed = refreshed?;
        if refreshed == *login {
            return Ok(false);
        }
        self.store_refreshed_oauth(entry.id, secrets.row, &refreshed)
            .await
    }

    async fn run_refresh(
        &self,
        home: &std::path::Path,
        key: &str,
        login: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let auth = home.join(hulahoop_core::credential::PI_AUTH_FILE);
        let directory = auth.parent().ok_or_else(|| anyhow!("no login directory"))?;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&auth)?
            .write_all(serde_json::json!({ key: login }).to_string().as_bytes())?;
        let mut command = tokio::process::Command::new(&self.pi_bin);
        command
            .args([
                "auth",
                "print-bearer-token",
                "--provider",
                key,
                "--min-expiry",
                "30m",
            ])
            .env_clear()
            .env("HOME", home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("NO_COLOR", "1")
            .envs(crate::signin::pass_through_env())
            .current_dir(home)
            .stdin(std::process::Stdio::null())
            // The bearer token itself: never read, never logged.
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let status = tokio::time::timeout(REFRESH_TIMEOUT, command.status())
            .await
            .map_err(|_| anyhow!("pi did not refresh within {REFRESH_TIMEOUT:?}"))?
            .map_err(|error| anyhow!("could not start pi: {}", error.kind()))?;
        if !status.success() {
            bail!("pi exited with {status}");
        }
        let written = std::fs::read(&auth)?;
        if written.len() > 64 * 1024 {
            bail!("pi wrote an oversized login file");
        }
        let written: serde_json::Value = serde_json::from_slice(&written)
            .map_err(|_| anyhow!("pi wrote an unreadable login file"))?;
        written
            .get(key)
            .cloned()
            .ok_or_else(|| anyhow!("pi's login file lost the provider"))
    }

    async fn pi_login_credential(
        &self,
        entry: &'static crate::connectors::Entry,
    ) -> Result<Credential> {
        let Some(secrets) = self.secrets(entry).await? else {
            return Ok(Credential::default());
        };
        let credential = crate::connectors::pi_login_credential(entry, &secrets);
        Ok(if credential.is_empty() {
            Credential::default()
        } else {
            credential
        })
    }

    /// Whether a stored secret can still act is the only honest definition of
    /// "connected": an app whose key cannot sign is not the app it claims to be,
    /// and a key the CLI would reject is not a login.
    pub async fn connections(&self) -> Result<Vec<Connection>> {
        let mut connections = Vec::with_capacity(Self::ENTRIES.len());
        let vault = self.vault()?;
        for entry in &crate::connectors::ENTRIES {
            let row = self.connector_row(entry.provider, entry.kind).await?;
            connections.push(Self::connection_of(entry, row.as_ref(), &vault));
        }
        Ok(connections)
    }

    fn connection_of(
        entry: &crate::connectors::Entry,
        row: Option<&ConnectorRow>,
        vault: &crate::vault::Vault,
    ) -> Connection {
        let (connected, app_id) = match row {
            None => (false, None),
            Some(row) => {
                let open = |field| Self::open_field(vault, &row.secret_ciphertext, field);
                let app_id = open("app_id");
                let private_key = open("private_key");
                // Sealed and openable is what every entry can prove locally;
                // a github app has one more answer, whether the key parses.
                let openable = app_id.is_some()
                    || private_key.is_some()
                    || ["secret", "token", "contents", "oauth"]
                        .into_iter()
                        .any(|field| open(field).is_some());
                let signs = private_key.as_deref().is_none_or(crate::github::can_sign);
                (openable && signs, if openable { app_id } else { None })
            }
        };
        Connection {
            id: entry.id.to_string(),
            provider: entry.provider.to_string(),
            kind: entry.kind.to_string(),
            group: entry.group.to_string(),
            name: entry.name.to_string(),
            icon: entry.icon.to_string(),
            desc: entry.desc.to_string(),
            enables: entry.enables.to_string(),
            connected,
            app_id,
            label: row.and_then(|row| row.label.clone()),
            connected_at: row.map(|row| row.updated_at),
            plans: crate::connectors::plans(entry.id)
                .iter()
                .map(|plan| ConnectorPlan {
                    id: plan.id.to_string(),
                    name: plan.name.to_string(),
                })
                .collect(),
            plan: row.and_then(|row| row.plan.clone()),
            harnesses: crate::connectors::harnesses(entry.id)
                .into_iter()
                .map(str::to_string)
                .collect(),
        }
    }

    /// The Pi providers a connected entry serves, for the model list. A row
    /// holding a secret field counts; nothing is opened, so the model list
    /// costs one query rather than a decryption per field.
    pub async fn connected_pi_providers(&self) -> Result<Vec<&'static str>> {
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("select provider, kind, secret_ciphertext from connectors")
                .fetch_all(&self.db.pool)
                .await?;
        let mut providers = Vec::new();
        for (provider, kind, payload) in rows {
            let Some(pi_provider) =
                crate::connectors::find(&provider, &kind).and_then(|entry| entry.pi_provider)
            else {
                continue;
            };
            let holds_secret = ["secret", "token", "contents", "oauth"]
                .into_iter()
                .any(|field| Self::payload_field(&payload, field).is_some());
            if holds_secret && !providers.contains(&pi_provider) {
                providers.push(pi_provider);
            }
        }
        // The entries' order, so the list does not depend on row order.
        providers.sort_by_key(|provider| {
            crate::connectors::ENTRIES
                .iter()
                .position(|entry| entry.pi_provider == Some(*provider))
        });
        Ok(providers)
    }

    /// Forget a stored credential. The loop stops acting as that provider, so the
    /// next attempt goes back to what the machine has until one is stored again.
    /// The plan goes with the row.
    pub async fn clear_connection(&self, id: &str) -> Result<Connection> {
        let entry =
            crate::connectors::entry(id).ok_or_else(|| anyhow!("unknown connector `{id}`"))?;
        sqlx::query("delete from connectors where provider = ? and kind = ?")
            .bind(entry.provider)
            .bind(entry.kind)
            .execute(&self.db.pool)
            .await?;
        Ok(Self::connection_of(entry, None, &self.vault()?))
    }

    /// Store a row's secret, replacing whatever it held. A replaced secret gets a
    /// new row id, so a run still holding the old login cannot hand a refreshed
    /// copy of it back over the new one.
    async fn write_connector(
        &self,
        provider: &str,
        kind: &str,
        payload: &str,
        label: Option<&str>,
    ) -> Result<()> {
        let now = crate::db::now_rfc3339();
        sqlx::query(
            "insert into connectors (id, provider, kind, secret_ciphertext, label, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?)
             on conflict(provider, kind) do update set
                 id = excluded.id,
                 secret_ciphertext = excluded.secret_ciphertext,
                 label = excluded.label,
                 updated_at = excluded.updated_at",
        )
        .bind(Uuid::now_v7())
        .bind(provider)
        .bind(kind)
        .bind(payload)
        .bind(label)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Store (or replace) a GitHub app. The key is sealed before it reaches the
    /// database, and the app id with it: both identify the account the loop can
    /// act as, so neither belongs in a page a backup would copy in the clear.
    pub async fn set_github_app(&self, app_id: &str, private_key: &str) -> Result<Connection> {
        let app_id = app_id.trim();
        let private_key = private_key.trim();
        if app_id.is_empty() {
            bail!("a github app needs an app id; GitHub shows it next to the app name");
        }
        if private_key.is_empty() {
            bail!("a github app needs its private key; GitHub generates the .pem once");
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[
            ("app_id", vault.seal_string(app_id)?),
            ("private_key", vault.seal_string(private_key)?),
        ]);
        self.write_connector(
            crate::github::PROVIDER,
            crate::connectors::KIND_GITHUB_APP,
            &payload,
            None,
        )
        .await?;
        self.refresh_slug(app_id, private_key).await;
        self.connection("github").await
    }

    /// Store an API key for an agent CLI. The key is sealed like every other
    /// secret, and the adapter it belongs to decides where it goes.
    pub async fn set_agent_key(&self, id: &str, key: &str) -> Result<Connection> {
        let entry = crate::connectors::entry(id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))?
            .to_owned();
        let key = key.trim();
        if key.is_empty() {
            bail!(
                "a key is required; the CLI uses it as {} credentials",
                entry.provider
            );
        }
        if entry.kind != crate::connectors::KIND_API_KEY {
            bail!("`{}` takes a login, not an API key", entry.name);
        }
        if entry.id == crate::decision::ENTRY {
            // One small question before anything is stored: a key that does
            // not work must not look connected. The model already chosen is
            // kept, so pasting a new key does not reset it.
            let chosen: Option<String> =
                sqlx::query_scalar("select plan from connectors where provider = ? and kind = ?")
                    .bind(entry.provider)
                    .bind(entry.kind)
                    .fetch_optional(&self.db.pool)
                    .await?
                    .flatten();
            crate::decision::Model {
                source: crate::decision::Source::OpenRouter,
                base: self.decision_api.clone(),
                key: key.to_string(),
                model: chosen.unwrap_or_else(|| crate::decision::DEFAULT_MODEL.to_string()),
                timeout: self.decision_timeout,
                input_price: None,
            }
            .check()
            .await?;
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("secret", vault.seal_string(key)?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some("api key"))
            .await?;
        self.connection(entry.id).await
    }

    /// Store the credentials file a CLI wrote when it logged in. The contents are
    /// copied into every run's scratch home, so a subscription is used by a run and
    /// never by the host.
    pub async fn set_agent_subscription(&self, id: &str, contents: &str) -> Result<Connection> {
        let entry = crate::connectors::entry(id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))?
            .to_owned();
        let contents = contents.trim();
        if !contents.starts_with('{') {
            bail!("paste the contents of the credentials file, which is JSON starting with `{{`");
        }
        if entry.kind != crate::connectors::KIND_SUBSCRIPTION {
            bail!("`{}` takes an API key, not a login", entry.name);
        }
        let Some(path) = crate::connectors::credentials_file(entry.provider) else {
            bail!("`{}` does not take a credentials file", entry.name);
        };
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("contents", vault.seal_string(contents)?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some(path))
            .await?;
        self.connection(entry.id).await
    }

    /// Store a token a login minted, for the CLIs that accept one in the
    /// environment. `claude setup-token` is the case this exists for: a token that
    /// lasts a year and rotates nothing, unlike the session file it replaces.
    pub async fn set_agent_token(&self, id: &str, token: &str) -> Result<Connection> {
        let entry = crate::connectors::entry(id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))?
            .to_owned();
        let token = token.trim();
        if token.len() < 20 {
            bail!("that does not look like a token; `claude setup-token` prints one line");
        }
        if entry.id != "claude-sub" {
            bail!("`{}` does not take a token", entry.name);
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("token", vault.seal_string(token)?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some("oauth token"))
            .await?;
        self.connection(entry.id).await
    }

    /// Seal the OAuth entry a sign-in produced. A new sign-in replaces the row's
    /// whole secret, a setup token or a pasted file included, so the newest login
    /// is the one runs use.
    pub(crate) async fn set_agent_oauth(
        &self,
        id: &str,
        oauth: &serde_json::Value,
        label: &str,
    ) -> Result<Connection> {
        let entry =
            crate::connectors::entry(id).ok_or_else(|| anyhow!("unknown connector `{id}`"))?;
        if !hulahoop_core::credential::is_oauth(oauth) {
            bail!("the sign-in did not produce an OAuth login");
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("oauth", vault.seal_string(&oauth.to_string())?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some(label))
            .await?;
        self.connection(entry.id).await
    }

    /// Keep the token a harness refreshed during a run (or a central refresh
    /// produced). Only the row the run was given, only a login shaped like one
    /// (`{type: "oauth", access, refresh, expires, accountId?, email?,
    /// scopes?}`, other fields dropped) that expires in the future but within
    /// 30 days, and only one that expires later than the stored login: two runs
    /// that refreshed the same subscription race, and the newest token wins. The
    /// refreshed fields are laid over the stored entry, so an account id or an
    /// email the refresh did not repeat survives. `updated_at` stays: it is when
    /// the person connected, not when a token rotated. Returns whether the entry
    /// was stored.
    pub async fn store_refreshed_oauth(
        &self,
        connector: &str,
        row_id: Uuid,
        oauth: &serde_json::Value,
    ) -> Result<bool> {
        let entry = crate::connectors::entry(connector)
            .ok_or_else(|| anyhow!("unknown connector `{connector}`"))?;
        let Some(refreshed) = crate::connectors::checked_oauth(oauth, now_ms()) else {
            return Ok(false);
        };
        let Some(row) = self.connector_row(entry.provider, entry.kind).await? else {
            return Ok(false);
        };
        if row.id != row_id {
            return Ok(false);
        }
        let vault = self.vault()?;
        let stored = Self::open_field(&vault, &row.secret_ciphertext, "oauth")
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        let newer = match (
            stored
                .as_ref()
                .and_then(hulahoop_core::credential::oauth_expires),
            refreshed
                .get("expires")
                .and_then(|expires| expires.as_f64()),
        ) {
            (Some(stored), Some(new)) => new > stored as f64,
            (Some(_), None) => false,
            (None, _) => true,
        };
        if !newer {
            return Ok(false);
        }
        let merged = crate::connectors::merge_oauth(stored.as_ref(), refreshed);
        let mut payload: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&row.secret_ciphertext).unwrap_or_default();
        payload.insert(
            "oauth".into(),
            serde_json::Value::String(vault.seal_string(&merged.to_string())?),
        );
        // Compare-and-swap on the old payload, so a sign-in or another hand-back
        // that landed in between is never overwritten by this one.
        let stored = sqlx::query(
            "update connectors set secret_ciphertext = ?
              where id = ? and secret_ciphertext = ?",
        )
        .bind(serde_json::Value::Object(payload).to_string())
        .bind(row.id)
        .bind(&row.secret_ciphertext)
        .execute(&self.db.pool)
        .await?
        .rows_affected();
        Ok(stored == 1)
    }

    /// Say which plan a connected entry is on. A plan with a published fee fills
    /// in Cost control's plan for every workspace, keeping any allowance already
    /// set there; a plan without one, or clearing the plan, leaves Cost control
    /// alone.
    pub async fn set_connector_plan(&self, id: &str, plan: Option<&str>) -> Result<Connection> {
        let entry =
            crate::connectors::entry(id).ok_or_else(|| anyhow!("unknown connector `{id}`"))?;
        let plan = match plan.map(str::trim).filter(|plan| !plan.is_empty()) {
            Some(plan) => Some(
                crate::connectors::plans(entry.id)
                    .iter()
                    .find(|known| known.id == plan)
                    .ok_or_else(|| anyhow!("`{}` has no plan `{plan}`", entry.name))?,
            ),
            None => None,
        };
        // The plan and Cost control's copy of it change together or not at all.
        let mut transaction = self.db.pool.begin().await?;
        let updated = sqlx::query("update connectors set plan = ? where provider = ? and kind = ?")
            .bind(plan.map(|plan| plan.id))
            .bind(entry.provider)
            .bind(entry.kind)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
        if updated == 0 {
            bail!("connect {} before choosing its plan", entry.name);
        }
        if let Some((plan, fee)) = plan.and_then(|plan| plan.fee.map(|fee| (plan, fee))) {
            let label = format!("{} · {}", entry.name, plan.name);
            let workspaces: Vec<(Uuid,)> = sqlx::query_as("select id from workspaces")
                .fetch_all(&mut *transaction)
                .await?;
            for (workspace,) in workspaces {
                sqlx::query(
                    "insert into cost_plans (workspace_id, connector_id, label, monthly_fee_usd, allowance_tokens)
                     values (?, ?, ?, ?, null)
                     on conflict(workspace_id, connector_id) do update set
                         label = excluded.label, monthly_fee_usd = excluded.monthly_fee_usd",
                )
                .bind(workspace)
                .bind(entry.id)
                .bind(&label)
                .bind(fee)
                .execute(&mut *transaction)
                .await?;
            }
        }
        transaction.commit().await?;
        self.connection(entry.id).await
    }

    /// One entry as the screen sees it.
    pub async fn connection(&self, id: &str) -> Result<Connection> {
        let all = self.connections().await?;
        all.into_iter()
            .find(|connection| connection.id == id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))
    }

    /// Ask GitHub which app this key belongs to and remember the slug. Best
    /// effort: no network keeps the app, and the slug is learned on a later call.
    async fn refresh_slug(&self, app_id: &str, private_key: &str) {
        if !crate::github::can_sign(private_key) {
            return;
        }
        let Ok(jwt) = crate::github::mint_token(app_id, private_key) else {
            return;
        };
        let Ok(http) = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .build()
        else {
            return;
        };
        match crate::github::fetch_slug(&http, &jwt).await {
            Ok(slug) => {
                if let Err(error) =
                    sqlx::query("update connectors set label = ? where provider = ? and kind = ?")
                        .bind(&slug)
                        .bind(crate::github::PROVIDER)
                        .bind(crate::connectors::KIND_GITHUB_APP)
                        .execute(&self.db.pool)
                        .await
                {
                    tracing::warn!(%error, "could not remember the app slug");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "github did not name the app; the slug stays unknown");
            }
        }
    }

    pub async fn commit_identity(&self) -> Result<(Option<String>, Option<String>)> {
        let Some(app) = self
            .stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
            .await?
        else {
            return Ok((None, None));
        };
        if !crate::github::can_sign(&app.private_key) {
            return Ok((None, None));
        }
        let slug = match app.slug.clone() {
            Some(slug) => Some(slug),
            // A stored app can predate the slug, and the slug is what makes the
            // commit address a GitHub bot instead of an unlinked string.
            None => {
                self.refresh_slug(&app.app_id, &app.private_key).await;
                self.stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
                    .await?
                    .and_then(|app| app.slug)
            }
        };
        Ok((Some(app.app_id.clone()), slug))
    }

    /// An installation token limited to `repo` and to `scope`'s permissions, or
    /// `None` when the repository is not on GitHub, no usable app is stored, or
    /// GitHub would not mint it. Never the app's JWT, which reaches every
    /// installation.
    pub async fn repo_token(
        &self,
        repo: &Repo,
        scope: &crate::github::TokenScope,
    ) -> Option<String> {
        let (owner, name) = crate::github::split_remote(repo.remote_url.as_deref()?)?;
        let jwt = self.github_token().await.ok().flatten()?;
        crate::github::installation_token_at(
            &crate::github::http_client(),
            &self.github_api,
            &jwt,
            &owner,
            &name,
            scope,
        )
        .await
        .map_err(|error| tracing::warn!(%error, "no repository token for this run"))
        .ok()
    }

    /// The app's JWT, for job payloads and minting installation tokens. `None` when no app is stored or the
    /// stored key cannot sign, because handing out a token nobody can verify is
    /// worse than handing out nothing.
    pub async fn github_token(&self) -> Result<Option<String>> {
        let Some(app) = self
            .stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
            .await?
        else {
            return Ok(None);
        };
        if !crate::github::can_sign(&app.private_key) {
            return Ok(None);
        }
        crate::github::mint_token(&app.app_id, &app.private_key).map(Some)
    }

    /// The token an agent's `gh` uses: an installation token for the run's
    /// repository, read-only. Never the app's JWT. `None` when the run has no
    /// repository, no GitHub remote, no usable app, or GitHub refuses the mint;
    /// the agent then has no token and the run goes on.
    pub async fn agent_github_token(&self, repo: Option<&Repo>) -> Option<String> {
        let (owner, name) = crate::github::split_remote(repo?.remote_url.as_deref()?)?;
        let jwt = self.github_token().await.ok().flatten()?;
        match crate::github::agent_token_at(
            &crate::github::http_client(),
            &self.github_api,
            &jwt,
            &owner,
            &name,
        )
        .await
        {
            Ok(token) => Some(token),
            Err(error) => {
                tracing::warn!("no GitHub token for the agent on {owner}/{name}: {error:#}");
                None
            }
        }
    }

    /// Give a never-described repository its first description: GitHub's, else
    /// its README's first line. A description already set, even an empty one a
    /// person chose, is kept. When GitHub could not be asked and the README has
    /// nothing, the column stays unset so a later fetch tries again.
    async fn seed_description(&self, repo_id: Uuid, readme: Option<&str>) -> Result<()> {
        let repo: Option<Repo> =
            sqlx::query_as("select * from repos where id = ? and description is null")
                .bind(repo_id)
                .fetch_optional(&self.db.pool)
                .await?;
        let Some(repo) = repo else {
            return Ok(());
        };
        let host = self.host_description(&repo).await;
        let seed = description_seed(host.as_ref().ok().and_then(Option::as_deref), readme);
        if seed.is_empty() && host.is_err() {
            return Ok(());
        }
        sqlx::query("update repos set description = ? where id = ? and description is null")
            .bind(seed)
            .bind(repo_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The repository's description on GitHub: `Ok(None)` when it is not on
    /// GitHub or no token can be had, an error when GitHub could not be read.
    async fn host_description(&self, repo: &Repo) -> Result<Option<String>> {
        let Some((owner, name)) = repo
            .remote_url
            .as_deref()
            .and_then(crate::github::split_remote)
        else {
            return Ok(None);
        };
        let Some(token) = self.agent_github_token(Some(repo)).await else {
            return Ok(None);
        };
        let body = crate::github::Github::new(&self.github_api, &token)
            .repo(&owner, &name)
            .await?;
        Ok(body["description"].as_str().map(str::to_string))
    }

    // ------------------------------------------------------------------ runs

    pub(crate) async fn live_run_on_issue(&self, issue_id: Uuid) -> Result<Option<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where issue_id = ? and status in ('queued','running') limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Any agent in this workspace: the one whose last run is oldest, so a status
    /// that says `any` gets a rotation through the roster instead of one
    /// favourite. The workflow names people by name; this is what `any` means
    /// when there is no name to look up.
    pub async fn any_agent(&self, workspace_id: Uuid) -> Result<Option<Uuid>> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "select a.id from agents a
               left join (select agent_id, max(created_at) as ran_at from runs group by agent_id) r
                 on r.agent_id = a.id
              where a.workspace_id = ?
              order by coalesce(r.ran_at, '') asc, a.name asc
              limit 1",
        )
        .bind(workspace_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(row.map(|(agent_id,)| agent_id))
    }

    pub async fn start_run(
        &self,
        issue_id: Uuid,
        agent_id: Option<Uuid>,
        parent_run_id: Option<Uuid>,
    ) -> Result<Run> {
        self.start_run_spending(issue_id, agent_id, parent_run_id, false)
            .await
    }

    /// [`Engine::start_run`], spending one of the task's turns with the run
    /// when `spend_turn` is set.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn start_run_spending(
        &self,
        issue_id: Uuid,
        agent_id: Option<Uuid>,
        parent_run_id: Option<Uuid>,
        spend_turn: bool,
    ) -> Result<Run> {
        let issue = self.issue(issue_id).await?;
        // A task with no repository still runs: the agent works in an empty
        // scratch directory, and its output is what it says and attaches.
        let repo: Option<Repo> = match issue.repo_id {
            Some(repo_id) => Some(
                sqlx::query_as("select * from repos where id = ?")
                    .bind(repo_id)
                    .fetch_one(&self.db.pool)
                    .await?,
            ),
            None => None,
        };

        // The workflow decides who works a status. When it names an agent, that
        // agent runs; `any` means whichever agent in the workspace has waited
        // longest. A status that names nobody starts nothing.
        let named = self.next_turn_agent(&issue).await?;
        let by_name = self
            .agent_for_name(issue.workspace_id, named.as_deref())
            .await?;
        let by_name = match (by_name, named.as_deref()) {
            (None, Some(name)) if name.eq_ignore_ascii_case("any") => {
                self.any_agent(issue.workspace_id).await?
            }
            (found, _) => found,
        };
        let agent_id = match (agent_id, by_name) {
            (Some(id), _) => id,
            (None, Some(id)) => id,
            // Nobody to run. Which of the two reasons it is decides what the
            // person reading the task has to do about it.
            (None, None) => {
                let queued: Vec<String> =
                    serde_json::from_str(&issue.turn_queue).unwrap_or_default();
                if !queued.is_empty() {
                    bail!(
                        "every agent the workflow names for {} has taken a turn there, so nothing starts until a person moves the task.",
                        issue.status_enum().title()
                    );
                }
                match named.as_deref() {
                    Some(name) => bail!(
                        "the workflow names {name} for {}, and no agent in this workspace answers to that name. Rename the agent, or name the agent the document means.",
                        issue.status_enum().title()
                    ),
                    None => bail!(
                        "the workflow names nobody for {}, so nothing starts. Give the status a `Users:` line naming an agent or `human`.",
                        issue.status_enum().title()
                    ),
                }
            }
        };

        // A probe is the only evidence about the CLI, so a run without one would
        // be a bet on an unknown binary. Probes run inside a checkout, so a
        // repo-less task has nothing to probe against and skips the gate.
        let preflight: Option<(i64, Option<String>)> = match issue.repo_id {
            Some(repo_id) => {
                sqlx::query_as(
                    "select ok, detail from agent_preflight where agent_id = ? and repo_id = ?",
                )
                .bind(agent_id)
                .bind(repo_id)
                .fetch_optional(&self.db.pool)
                .await?
            }
            None => Some((1, None)),
        };
        match (preflight, issue.repo_id) {
            (None, Some(repo_id)) => {
                let agent = self.agent(agent_id).await?;
                self.queue_job(
                    repo_id,
                    Some(issue_id),
                    "preflight",
                    serde_json::json!({
                        "agent_id": agent_id,
                        "adapter": agent.adapter,
                        "model": agent.model,
                    }),
                )
                .await?;
                bail!(
                    "agent {agent_id} has not passed preflight on this repo yet. A probe was queued; retry when Settings shows it green."
                );
            }
            (Some((0, detail)), _) => bail!(
                "agent {agent_id} failed its preflight: {}. Fix the adapter setup in Settings, then re-run the probe.",
                detail.unwrap_or_default()
            ),
            _ => {}
        }

        if let Some(live) = self.live_run_on_issue(issue_id).await? {
            bail!("a run is already active on this issue ({})", live.id);
        }
        // Runs on one repository no longer wait for each other here: each task
        // has its own checkout, the runner takes turns on the shared mirror, and
        // the run is queued until the host has room for it (`claim_run`).

        // The cap counts runs since the last human override, so clearing it is a
        // deliberate act rather than a side effect of a new attempt.
        let count = self.runs_since_cap(&issue).await?;
        if count >= hulahoop_core::RUNS_PER_ISSUE {
            let excluded = cap_excluded_note(self.runs_excluded_from_cap(&issue).await?);
            bail!(
                "this issue has used {count} of {} runs. {excluded}Human override required: call clearRunCap to continue.",
                hulahoop_core::RUNS_PER_ISSUE
            );
        }

        // The model is frozen onto the run: a roster edit later must not rewrite
        // what a past run cost.
        let run_agent = self.agent(agent_id).await?;

        // A turn starts where the turn before it ended. The parent is the run the
        // workflow handed over from, so its head is the base; with no parent the
        // repository's own base bookmark is. A turn that reads and changes nothing
        // publishes nothing, so the next turn in line still starts from the last
        // head that carried a change. A repo-less run has no bookmarks at all.
        let repo_base = repo
            .as_ref()
            .map(|repo| repo.base_bookmark.clone())
            .unwrap_or_default();
        let base_bookmark = match parent_run_id {
            Some(parent_id) => {
                let parent: Run = sqlx::query_as("select * from runs where id = ?")
                    .bind(parent_id)
                    .fetch_optional(&self.db.pool)
                    .await?
                    .ok_or_else(|| anyhow!("parent run {parent_id} not found"))?;
                match parent.head_bookmark.clone() {
                    Some(head) => head,
                    // A review publishes nothing, and neither does a turn that only
                    // asked. The work still sits on the newest head the issue has, so
                    // a later turn starts there instead of on the repository's base.
                    None => self
                        .newest_head(issue_id)
                        .await?
                        .unwrap_or_else(|| repo_base.clone()),
                }
            }
            None => repo_base.clone(),
        };
        let attempt = issue.attempt + 1;

        let run_id = Uuid::now_v7();
        let artifact_dir = contract::run_artifact_dir(&self.db.data_dir, &run_id);
        std::fs::create_dir_all(&artifact_dir)?;
        // The revision names what the agent was told: the binary's version and the
        // instructions it carried. A roster edit that rewrites them changes it.
        let prompt_revision = format!(
            "{}+{}",
            env!("CARGO_PKG_VERSION"),
            sha256_hex(run_agent.agents_md.as_bytes())
        );

        let price = crate::models::price_per_token(&run_agent.model);
        let mut write = self.db.pool.begin().await?;
        sqlx::query(
            "insert into runs (id, issue_id, repo_id, agent_id, model, adapter_snapshot, connector_id,
                chosen_connector, price_in_per_million, price_out_per_million, attempt, base_bookmark,
                base_revision, prompt_revision, artifact_dir, parent_run_id, status, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued', ?)",
        )
        .bind(run_id)
        .bind(issue_id)
        .bind(issue.repo_id)
        .bind(agent_id)
        .bind(&run_agent.model)
        .bind(&run_agent.adapter)
        .bind(&run_agent.connector)
        .bind(&run_agent.connector)
        .bind(price.map(|(input, _)| input * 1_000_000.0))
        .bind(price.map(|(_, output)| output * 1_000_000.0))
        .bind(attempt)
        .bind(&base_bookmark)
        // The base is a revision expression, not a frozen hash: a turn starts on the
        // bookmark its predecessor published, and resolving it here would mean a
        // second process to ask jj. Storing the bookmark keeps the run on the head
        // that was reviewed, even after another attempt moves it. A repo-less run
        // has no revision to start from.
        .bind(repo.as_ref().map(|_| &base_bookmark))
        .bind(&prompt_revision)
        .bind(artifact_dir.display().to_string())
        // The parent is how the next turn reads the one before it (a review's
        // findings, a handover); dropping it left reworks without the review.
        .bind(parent_run_id)
        .bind(crate::db::now_rfc3339())
        .execute(&mut *write)
        .await?;

        // The agent that picks a task up assigns itself, so the board shows who
        // has it. This is a label for people: dispatch reads WORKFLOWS.md, never
        // the assignee, and a person may reassign at any time. The turn the run
        // takes is spent in the same write as the run itself, so a refund for
        // a run that fails at once always finds it spent.
        sqlx::query(
            "update issues set run_count = run_count + 1, attempt = ?, assignee_type = 'agent', assignee_id = ?, updated_at = ?, turns_used = turns_used + ? where id = ?",
        )
        .bind(issue.attempt + 1)
        .bind(agent_id.to_string())
        .bind(crate::db::now_rfc3339())
        .bind(i64::from(spend_turn))
        .bind(issue_id)
        .execute(&mut *write)
        .await?;
        write.commit().await?;

        // Starting a run never moves the task. An agent works *in* the status it
        // was dispatched for — `To do` stays `To do` while the Architect plans —
        // and the move happens when the run finishes and the workflow hands over.
        // The old pipeline advanced on Start; with turns that would skip the rest
        // of a status's team.
        self.run(run_id).await
    }

    pub async fn agent(&self, id: Uuid) -> Result<crate::model::Agent> {
        sqlx::query_as::<_, crate::model::Agent>("select * from agents where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("agent {id} not found"))
    }

    pub async fn run(&self, id: Uuid) -> Result<Run> {
        sqlx::query_as::<_, Run>("select * from runs where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("run {id} not found"))
    }

    pub async fn cancel_run(&self, run_id: Uuid) -> Result<Run> {
        let run = self.run(run_id).await?;
        if !run.status_enum().is_live() {
            bail!("run {run_id} is already {}", run.status_enum());
        }
        if let Some(pgid) = run.pgid {
            kill_process_group(pgid as i32);
        }
        // The stream the run already wrote is the only record of what it spent. A
        // cancelled run reports it instead of reading as a run that spent nothing.
        let usage = self.run_usage(&run, None).await;
        let (tokens_in, tokens_out) = (usage.input_total(), usage.output);
        sqlx::query("update runs set status = 'cancelled', finished_at = ?, error = 'cancelled by a human', tokens_in = ?, tokens_out = ? where id = ?")
            .bind(crate::db::now_rfc3339())
            .bind(tokens_in)
            .bind(tokens_out)
            .bind(run_id)
            .execute(&self.db.pool)
            .await?;
        persist_run_metrics(&self.db, &run, &usage, Some("cancelled by a human")).await?;
        self.publish_diff(run_id);
        // Cancelling a run leaves the issue where it was: a misclick costs one
        // run, never the issue.
        self.transition(run.issue_id, IssueEvent::CancelRun)
            .await
            .ok();
        self.run(run_id).await
    }

    // ------------------------------------------------------------------ gate

    pub async fn resume_issue(&self, issue_id: Uuid, answer: &str) -> Result<Issue> {
        self.resume_issue_as(issue_id, answer, None).await
    }

    /// [`Self::resume_issue`] on behalf of a person, who is named on the answer.
    pub async fn resume_issue_as(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = self.issue(issue_id).await?;
        if issue.status_enum() != IssueStatus::Blocked {
            bail!("the issue is {}, not blocked", issue.status_enum());
        }
        let pinned: Option<(String, String, Option<Uuid>)> = match issue.pinned_comment_id {
            Some(id) => {
                sqlx::query_as("select body, author_type, run_id from comments where id = ?")
                    .bind(id)
                    .fetch_optional(&self.db.pool)
                    .await?
            }
            None => None,
        };
        // Only an agent asks a question. What the server pins is its reason for
        // stopping the task, and a person can block a task with no word at all:
        // neither has anything to answer, so resuming needs no answer either.
        let asked = pinned
            .as_ref()
            .is_some_and(|(_, author, _)| author == "agent");
        let asking_run = pinned
            .as_ref()
            .and_then(|(_, _, run)| *run)
            .filter(|_| asked);
        let answer = answer.trim();
        if answer.is_empty() && asked {
            bail!("the agent asked a question; answer it to resume the task");
        }
        let question = pinned.map(|(body, _, _)| body).unwrap_or_default();
        // Where the answer sends the task is settled before anything is written:
        // an answer that cannot move the task must not leave a comment behind.
        let restored = hulahoop_core::resume_to(
            issue
                .status_before_blocked
                .as_deref()
                .and_then(IssueStatus::parse),
        )
        .ok_or_else(|| {
            anyhow!("this task has no status to return to; move it where it should go instead")
        })?;
        if answer.is_empty() {
            // Nothing was asked and nothing was said, so there is no pair for the
            // next turn to read. The pin goes now: left in place, the next run
            // would be handed the server's reason beside some older comment.
            sqlx::query("update issues set pinned_comment_id = null where id = ?")
                .bind(issue_id)
                .execute(&self.db.pool)
                .await?;
        } else {
            let body = if question.is_empty() {
                format!("Answer: {answer}")
            } else {
                format!("Answer to \"{question}\":\n\n{answer}")
            };
            let comment = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Human,
                    actor.map(|id| id.to_string()).as_deref(),
                    &body,
                    false,
                )
                .await?;
            if asked {
                // Saving a memory never blocks the answer: the task must move.
                if let Err(error) = self
                    .remember_answer(&issue, comment, &question, answer)
                    .await
                {
                    tracing::warn!(%issue_id, "saving the answer as a memory: {error:#}");
                }
            }
        }
        // The question stays pinned until a turn carries it: the pin is what puts
        // the pair in the next run's input, so it retires with the run that reads
        // it (`build_run_spec`), not with the answer that is only half of it.
        sqlx::query("update issues set status = ?, status_before_blocked = null, updated_at = ? where id = ?")
            .bind(restored.as_str())
            .bind(crate::db::now_rfc3339())
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        // An answer is a person's act, the same as a move: the status the task
        // returns to brings its own round of turns, so the queue belongs to that
        // status again.
        let _ = self.reset_turns(issue_id, restored).await;
        // The answer goes to whoever asked. The document's order would hand it
        // to the first name in the status, and when the reviewer asked that is
        // the developer: a turn with nothing to do, then a review from scratch.
        if let Some(run) = asking_run {
            if let Err(error) = self.asker_takes_the_next_turn(issue_id, run).await {
                tracing::warn!(%issue_id, "giving the answer to the agent that asked: {error:#}");
            }
        }
        let issue = self.issue(issue_id).await?;
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!("the answered turn could not start: {error}"),
                    false,
                )
                .await;
        }
        self.issue(issue_id).await
    }

    // ------------------------------------------------------------- runner api

    pub async fn queue_job(
        &self,
        repo_id: Uuid,
        issue_id: Option<Uuid>,
        kind: &str,
        payload: serde_json::Value,
    ) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into runner_jobs (id, repo_id, issue_id, kind, payload, status, created_at)
             values (?, ?, ?, ?, ?, 'queued', ?)",
        )
        .bind(id)
        .bind(repo_id)
        .bind(issue_id)
        .bind(kind)
        .bind(payload.to_string())
        .bind(crate::db::now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// Keeps a run alive and answers with its status, so a runner still
    /// working on a run the server has cancelled or declared dead stops it. A
    /// pid or pgid of zero says the agent has exited: a cancel must not
    /// signal a group whose number the system may since have handed out
    /// again.
    pub async fn heartbeat(
        &self,
        run_id: Uuid,
        pid: Option<i64>,
        pgid: Option<i64>,
    ) -> Result<Option<String>> {
        sqlx::query(
            "update runs set last_heartbeat_at = ?,
                pid = case when ? = 0 then null else coalesce(?, pid) end,
                pgid = case when ? = 0 then null else coalesce(?, pgid) end
              where id = ?",
        )
        .bind(crate::db::now_rfc3339())
        .bind(pid)
        .bind(pid)
        .bind(pgid)
        .bind(pgid)
        .bind(run_id)
        .execute(&self.db.pool)
        .await?;
        let status: Option<(String,)> = sqlx::query_as("select status from runs where id = ?")
            .bind(run_id)
            .fetch_optional(&self.db.pool)
            .await?;
        Ok(status.map(|(status,)| status))
    }

    pub async fn append_event(
        &self,
        run_id: Uuid,
        kind: &str,
        payload: serde_json::Value,
    ) -> Result<()> {
        let (next,): (i64,) =
            sqlx::query_as("select coalesce(max(seq), 0) + 1 from run_events where run_id = ?")
                .bind(run_id)
                .fetch_one(&self.db.pool)
                .await?;
        sqlx::query("insert or ignore into run_events (id, run_id, seq, kind, payload, created_at) values (?, ?, ?, ?, ?, ?)")
            .bind(Uuid::now_v7())
            .bind(run_id)
            .bind(next)
            .bind(kind)
            .bind(payload.to_string())
            .bind(crate::db::now_rfc3339())
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Records what a run reported and moves its task on from there.
    /// What a run recorded through MCP's turn-result tools; `None` when it
    /// recorded nothing.
    pub async fn turn_result(&self, run_id: Uuid) -> Result<Option<TurnResult>> {
        Ok(sqlx::query_as(
            "select verdict, question, commit_title, repo_id, repo_reason, split from run_turn_results where run_id = ?",
        )
        .bind(run_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether `run` was created before the server that dropped the text
    /// markers first started: an old runner may still be finishing it, and
    /// what that runner read from the closing message is honoured once.
    async fn legacy_marker_run(&self, run: &Run) -> Result<bool> {
        let cutover: Option<String> =
            sqlx::query_scalar("select value from meta where key = 'marker_cutover_at'")
                .fetch_optional(&self.db.pool)
                .await?;
        let created: Option<String> =
            sqlx::query_scalar("select created_at from runs where id = ?")
                .bind(run.id)
                .fetch_optional(&self.db.pool)
                .await?;
        let parse = |at: &str| chrono::DateTime::parse_from_rfc3339(at).ok();
        Ok(
            match (
                cutover.as_deref().and_then(parse),
                created.as_deref().and_then(parse),
            ) {
                (Some(cutover), Some(created)) => created < cutover,
                _ => false,
            },
        )
    }

    /// Records the instant this server, which reads no text markers, first
    /// started. Kept for one release; see `legacy_marker_run`.
    pub async fn record_marker_cutover(&self) -> Result<()> {
        sqlx::query("insert or ignore into meta (key, value) values ('marker_cutover_at', ?)")
            .bind(crate::db::now_rfc3339())
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub async fn complete_run(&self, run_id: Uuid, mut payload: RunCompletion) -> Result<Run> {
        let run = self.run(run_id).await?;
        // What the run used is kept whatever happens below: a completion the
        // server then fails to process still measured the host.
        self.record_resources(
            run_id,
            payload.peak_memory_bytes,
            payload.cpu_cores,
            payload.disk_growth_bytes,
            payload.resource_scope.as_deref(),
            (payload.peak_process_bytes, payload.cores_allowed),
        )
        .await?;
        if let Some(sandbox) = payload.sandbox.as_deref() {
            sqlx::query("update runs set sandbox = ? where id = ?")
                .bind(sandbox)
                .bind(run_id)
                .execute(&self.db.pool)
                .await?;
        }
        // A person cancelled it: the runner's report of the killed agent (exit 143
        // and its last output) must not turn the cancel into a failure.
        if run.status_enum() == RunStatus::Cancelled {
            return Ok(run);
        }
        // How the turn ended is what it recorded through the tools, and
        // nothing else. Only a run an old runner started before the upgrade
        // may still carry what that runner read out of its closing message.
        match self.turn_result(run_id).await? {
            Some(result) if result.question.is_some() => {
                payload.question = result.question;
                payload.verdict = None;
            }
            Some(result) if result.verdict.is_some() => {
                payload.verdict = result.verdict;
                payload.question = None;
            }
            _ if self.legacy_marker_run(&run).await? => {}
            _ => {
                payload.verdict = None;
                payload.question = None;
            }
        }
        let issue = self.issue(run.issue_id).await?;
        let status = RunStatus::parse(&payload.status)
            .ok_or_else(|| anyhow!("unknown run status {}", payload.status))?;

        // What the agent said when it finished, trimmed to a length a person will
        // read. Kept on the run, shown as a comment, handed to the next turn.
        let summary: Option<String> = {
            let body = payload.body.trim();
            let mut text: String = body.chars().take(SUMMARY_CHARS).collect();
            let dropped = body.chars().count().saturating_sub(SUMMARY_CHARS);
            if dropped > 0 {
                text.push_str(&format!(
                    "\n\n[summary trimmed: {dropped} characters dropped]"
                ));
            }
            (!text.is_empty()).then_some(text)
        };

        // A plan is the turn's work, so it counts as saying something.
        let plan = payload
            .plan
            .as_deref()
            .filter(|plan| !plan.trim().is_empty());

        // The runner reports the paths it saw; the diff is the fallback because a
        // runner that crashed before naming them still left a patch behind.
        let changed_paths = if payload.changed_paths.is_empty() {
            diff::summarize(&payload.diff).files
        } else {
            payload.changed_paths.clone()
        };
        let verdict = diff::classify(&payload.diff);
        let diff_sha = sha256_hex(payload.diff.as_bytes());
        let artifact_dir = std::path::Path::new(&run.artifact_dir);
        std::fs::create_dir_all(artifact_dir)?;
        std::fs::write(artifact_dir.join("diff.patch"), &payload.diff)?;
        let usage = self.run_usage(&run, payload.transcript.as_deref()).await;
        let (tokens_in, tokens_out) = (usage.input_total(), usage.output);

        let mut flags = verdict.flags.clone();
        if payload.artifact_limit_hit {
            flags.push(RunFlag::ArtifactLimit);
        }
        let flags_json =
            serde_json::to_string(&flags.iter().map(|f| f.as_str()).collect::<Vec<_>>())?;

        let mut final_status = status;
        let mut error = payload.error.clone();

        // A run that changed nothing did no work. pi exits 0 even when its provider
        // rejected the model, so "the process ended" is not evidence that the turn ran;
        // without this, the issue sits at tests_in_progress offering a suite to freeze
        // that was never written.
        let asked = payload
            .question
            .as_deref()
            .is_some_and(|question| !question.trim().is_empty());
        let answered = payload
            .verdict
            .as_deref()
            .is_some_and(|verdict| !verdict.trim().is_empty());
        // A turn that recorded no result owed one. If it did nothing at all,
        // or its harness never reached the model, it failed. Otherwise it did
        // something, and a 44-minute review that forgot its tool call is still
        // a review: it is not failed and not guessed at; its message is posted
        // and a person decides what it meant.
        let planned = plan.is_some();
        let owed = final_status == RunStatus::Succeeded && !asked && !answered;
        let silent = owed && changed_paths.is_empty() && summary.is_none() && !planned;
        let parked = owed && !silent && adapter_failure(&payload).is_none();
        if owed && !parked {
            final_status = RunStatus::Failed;
            error = Some(match adapter_failure(&payload) {
                Some(reason) => format!(
                    "the agent changed no files: {reason}. Nothing was run for this turn, so the issue stays where it is; fix the agent in Settings and retry."
                ),
                None if run.repo_id.is_none() => "the agent said nothing. A task with no repository reports its work in the closing message, so a silent turn did no work; check its transcript in the run log, then retry.".to_string(),
                None => "the agent changed no files and said nothing. A turn that edits nothing did no work; check its transcript in the run log, then retry.".to_string(),
            });
        }
        // A decision model connected reads the closing message of a turn that
        // recorded nothing. Its reading is shown to the person as a
        // suggestion; it never moves the task.
        let reading = match summary.as_deref() {
            Some(text) if parked => self.read_turn(&run, text, changed_paths.len()).await,
            _ => None,
        };

        if final_status == RunStatus::Succeeded && payload.artifact_limit_hit {
            final_status = RunStatus::Failed;
            error = Some(format!(
                "the run wrote more than {} MB of artifacts and was stopped",
                hulahoop_core::ARTIFACT_LIMIT_BYTES / (1024 * 1024)
            ));
        }

        let finished = Utc::now().to_rfc3339();
        sqlx::query(
            "update runs set status = ?, exit_code = ?, error = ?, diff_sha = ?, flags = ?,
                changed_paths = ?, head_revision = coalesce(?, head_revision),
                commit_name = ?, commit_email = ?, tokens_in = ?, tokens_out = ?,
                summary = ?, finished_at = ? where id = ?",
        )
        .bind(final_status.as_str())
        .bind(payload.exit_code)
        .bind(&error)
        .bind(&diff_sha)
        .bind(&flags_json)
        .bind(serde_json::to_string(&changed_paths)?)
        .bind(&payload.commit)
        .bind(&payload.commit_name)
        .bind(&payload.commit_email)
        .bind(tokens_in)
        .bind(tokens_out)
        .bind(summary.as_deref())
        .bind(&finished)
        .bind(run_id)
        .execute(&self.db.pool)
        .await?;
        // Whoever watches the run live sees the diff it finished with, and
        // learns from `live: false` that nothing more is coming.
        self.publish_diff(run_id);
        let category_reason = if final_status == RunStatus::TimedOut {
            Some("timed out")
        } else {
            error.as_deref()
        };
        persist_run_metrics(&self.db, &run, &usage, category_reason).await?;
        // Why it failed, as a decision model reads the error, when one is
        // connected and sure. The keyword match above stays as the fallback
        // and is recorded beside the model's answer. A timeout needs no
        // reading, and a cancelled run never gets here.
        if final_status == RunStatus::Failed {
            if let Some(reason) = category_reason {
                let keyword: Option<String> =
                    sqlx::query_scalar("select failure_category from runs where id = ?")
                        .bind(run_id)
                        .fetch_optional(&self.db.pool)
                        .await?
                        .flatten();
                // A run the host or the server cut short is not a question for a
                // model: its category keeps it out of the run cap.
                let lost = keyword.as_deref() == Some("runner");
                let read = if lost {
                    None
                } else {
                    self.read_failure(&run, reason, keyword.as_deref()).await
                };
                if let Some(category) = read {
                    sqlx::query("update runs set failure_category = ? where id = ?")
                        .bind(&category)
                        .bind(run_id)
                        .execute(&self.db.pool)
                        .await?;
                }
            }
        }
        // What a turn *was* is read from what it did. A turn that recorded a
        // verdict judged the work before it; anything else is work, and
        // its commit becomes the head the next turn starts from and the pull
        // request carries. Who the agent is decides none of this.
        //
        // A verdict is only a review when there is something behind the turn to
        // judge: the first turn of a status has no work before it, so its
        // verdict is a statement about its own work, and the task moves on.
        let judged = matches!(
            payload.verdict.as_deref(),
            Some("approved") | Some("changes_requested")
        ) && self.run_under_review(&issue, Some(run.id)).await.is_ok();

        // An agent that worked and said nothing leaves the next turn guessing. Its
        // closing message is the handover, so it is shown where a person reads the
        // task and handed to whoever works it next. A judgement is not a handover:
        // it is stored as the review it was, in the words the reviewer wrote. For
        // the same reason a review never writes the plan: it judges the plan, it
        // does not replace it.
        let plan_line = match plan.filter(|_| final_status == RunStatus::Succeeded && !judged) {
            Some(content) => {
                let author = self
                    .author_name("agent", Some(&run.agent_id.to_string()))
                    .await?;
                let stored = self
                    .store_plan(&issue, content.to_string(), author, true)
                    .await?;
                Some(format!(
                    "Plan: {} (open it among the task's artifacts)",
                    stored.title
                ))
            }
            None => None,
        };
        if !judged && final_status == RunStatus::Succeeded {
            let comment = match (summary.as_deref(), plan_line) {
                (Some(text), Some(line)) => Some(format!("{text}\n\n{line}")),
                (Some(text), None) => Some(text.to_string()),
                (None, line) => line,
            };
            if let Some(text) = comment.as_deref() {
                self.comment_on_run(
                    run.issue_id,
                    hulahoop_core::AuthorType::Agent,
                    Some(&run.agent_id.to_string()),
                    text,
                    false,
                    Some(run.id),
                )
                .await?;
            }
        }

        if let Some(question) = payload.question.as_deref().filter(|q| !q.trim().is_empty()) {
            // A turn that had to choose a repository and asked instead leaves
            // the list beside its question, for the person who answers.
            let choosing = self.open_repository_choice(&issue).await?;
            let question = if choosing.is_empty() {
                question.to_string()
            } else {
                format!(
                    "{question}\n\nThe repositories of this project:\n{}",
                    crate::repo_choice::repository_lines(&choosing)
                )
            };
            self.comment_on_run(
                run.issue_id,
                hulahoop_core::AuthorType::Agent,
                Some(&run.agent_id.to_string()),
                &question,
                true,
                Some(run.id),
            )
            .await?;
            // A turn can change the work and still ask something. What it changed
            // is the newest head all the same: the reviewer judges it, the pull
            // request shows it, whatever the person answers.
            if !judged && final_status == RunStatus::Succeeded {
                self.publish_head(&issue, &run, payload.commit.as_deref())
                    .await?;
            }
            self.transition(run.issue_id, IssueEvent::Blocked).await?;
            return self.run(run_id).await;
        }

        if parked && final_status == RunStatus::Succeeded {
            // The closing message is already on the task, just above this note.
            // What a turn changed is the newest head all the same.
            self.publish_head(&issue, &run, payload.commit.as_deref())
                .await?;
            let agent = self
                .author_name("agent", Some(&run.agent_id.to_string()))
                .await?;
            let note = waiting_note(
                &agent,
                payload.reminded,
                summary.is_some(),
                reading.as_ref(),
            );
            self.comment(
                run.issue_id,
                hulahoop_core::AuthorType::Server,
                None,
                &note,
                true,
            )
            .await?;
            self.transition(run.issue_id, IssueEvent::Blocked).await?;
            return self.run(run_id).await;
        }

        if judged {
            if final_status == RunStatus::Succeeded {
                let verdict = self.record_review(&issue, &run, &payload).await?;
                // A rejection keeps the task in its status and starts the round
                // again: the document's first agent reworks, the reviewer judges
                // the new head. `Turns:` is what stops the loop.
                if verdict == "approved" {
                    if !self.settle_repository(&issue, &run).await? {
                        return self.run(run_id).await;
                    }
                    self.advance_after_turn(run.issue_id, run.agent_id).await?;
                } else {
                    self.hand_back_for_rework(run.issue_id).await?;
                }
            } else {
                // A review that never finished judged nothing, so the task waits
                // for a person or a retry.
                let _ = self.transition(run.issue_id, IssueEvent::CancelRun).await;
            }
        } else {
            match final_status {
                RunStatus::Succeeded => {
                    self.publish_head(&issue, &run, payload.commit.as_deref())
                        .await?;
                    // Where the work goes next is the document's decision, not a
                    // constant in here: take the status's first move. A move into
                    // review is what earns a pull request — everything else is just
                    // the next step of the flow, and the run that lands there is the
                    // one a reviewer will be shown.
                    // The turn is spent. If the status names another agent who has
                    // not worked it yet, the task stays here and the queue moves on;
                    // only a status nobody is owed a turn in hands the task over.
                    // A turn that had to choose a repository hands over only
                    // with one.
                    if !self.settle_repository(&issue, &run).await? {
                        return self.run(run_id).await;
                    }
                    self.advance_after_turn(run.issue_id, run.agent_id).await?;
                }
                _ => {
                    // A failed attempt leaves the task where it is so the human, or
                    // a retry, decides what happens next.
                    let _ = self.transition(run.issue_id, IssueEvent::CancelRun).await;
                }
            }
        }

        self.run(run_id).await
    }

    /// Runs the task has used since a person last allowed more. Failed runs
    /// count, across every agent, but a run cancelled by a person or lost to the
    /// runner or the server was not an attempt at the work and does not.
    pub async fn runs_since_cap(&self, issue: &Issue) -> Result<i64> {
        let (count,): (i64,) = sqlx::query_as(
            "select count(*) from runs where issue_id = ? and created_at >= ? and status != 'cancelled' and coalesce(failure_category, '') != 'runner'",
        )
        .bind(issue.id)
        .bind(cap_cleared_since(issue))
        .fetch_one(&self.db.pool)
        .await?;
        Ok(count)
    }

    /// The runs `runs_since_cap` leaves out: `(cancelled by a person, lost to the
    /// runner or the server)`. A cancelled run counts as cancelled only.
    pub async fn runs_excluded_from_cap(&self, issue: &Issue) -> Result<(i64, i64)> {
        let (cancelled, runner): (i64, i64) = sqlx::query_as(
            "select coalesce(sum(status = 'cancelled'), 0), coalesce(sum(status != 'cancelled' and failure_category = 'runner'), 0) from runs where issue_id = ? and created_at >= ?",
        )
        .bind(issue.id)
        .bind(cap_cleared_since(issue))
        .fetch_one(&self.db.pool)
        .await?;
        Ok((cancelled, runner))
    }

    /// A person allows another round of runs. The count starts again, and the
    /// agent the workflow was waiting on starts now instead of on the next
    /// event, which may never come.
    pub async fn clear_run_cap(&self, issue_id: Uuid) -> Result<Issue> {
        let now = crate::db::now_rfc3339();
        sqlx::query("update issues set run_cap_cleared_at = ?, updated_at = ? where id = ?")
            .bind(&now)
            .bind(&now)
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        let issue = self.issue(issue_id).await?;
        Box::pin(self.dispatch_if_agent_owns(&issue)).await?;
        self.issue(issue_id).await
    }

    /// A review asked for changes: everybody in the status is owed a turn again,
    /// in the document's order, and the first of them starts now.
    async fn hand_back_for_rework(&self, issue_id: Uuid) -> Result<()> {
        sqlx::query("update issues set turn_served = '[]' where id = ?")
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        let issue = self.issue(issue_id).await?;
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!(
                        "the review asked for changes, but the rework could not start: {error}"
                    ),
                    false,
                )
                .await;
        }
        Ok(())
    }

    /// What happens when a turn is spent and the work is not blocked: the status
    /// hands over to the next agent it names, or to the first move the document
    /// declares out of it. A handover into review is what earns a pull request,
    /// and the reviewer is shown the run that put it there.
    async fn advance_after_turn(&self, issue_id: Uuid, agent_id: Uuid) -> Result<()> {
        let issue = self.issue(issue_id).await?;
        let _ = self.mark_served(&issue, agent_id).await;
        let issue = self.issue(issue_id).await?;
        if let Some(next) = self.next_turn_agent(&issue).await? {
            if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
                let _ = self
                    .comment(
                        issue.id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &format!("the next agent could not start: {error}"),
                        false,
                    )
                    .await;
                return Ok(());
            }
            self.block_if_stalled(issue_id, agent_id, &next).await?;
            return Ok(());
        }
        let target = self
            .workflow_handoff(issue.workspace_id, issue.status_enum())
            .await?
            .unwrap_or(IssueStatus::InReview);
        if target == IssueStatus::InReview {
            // A repo-less task publishes no heads; its newest finished turn is
            // the work a reviewer reads.
            let query = if issue.repo_id.is_some() {
                "update issues set current_run_id = (select id from runs where issue_id = ? and status = 'succeeded' and head_bookmark is not null order by created_at desc limit 1) where id = ?"
            } else {
                "update issues set current_run_id = (select id from runs where issue_id = ? and status = 'succeeded' order by created_at desc limit 1) where id = ?"
            };
            sqlx::query(query)
                .bind(issue_id)
                .bind(issue_id)
                .execute(&self.db.pool)
                .await?;
        }
        // Moving into In review opens the pull request (`move_to`).
        self.move_to(issue_id, target).await?;
        Ok(())
    }

    /// A handover that started nobody leaves the task idle in a status agents
    /// own, with nothing on the board to say so. Waiting helps nobody, so the
    /// task goes to a person with the reason. The usual case: a rework that
    /// changed nothing, handing the reviewer the head it already judged.
    /// Records the work a turn published as the task's newest head.
    async fn publish_head(&self, issue: &Issue, run: &Run, commit: Option<&str>) -> Result<()> {
        if commit.is_some() {
            let bookmark = format!("issue/{}/head/{}", issue.id, run.attempt);
            // The revision is what the reviewer and the pull request point at, so
            // it is recorded with the bookmark that names it. A turn that changed
            // nothing published nothing, and its base stays the head the work is
            // actually on.
            sqlx::query("update runs set head_bookmark = ?, head_revision = coalesce(?, head_revision) where id = ?")
                .bind(&bookmark)
                .bind(commit)
                .bind(run.id)
                .execute(&self.db.pool)
                .await?;
            // An open pull request follows the work: a rework that publishes a new
            // head pushes it there, so what a person reads and merges is never an
            // older version.
            let issue = self.issue(issue.id).await?;
            if issue.pr_number.is_some() {
                self.ensure_pull_request(&issue).await?;
            }
        }
        // The newest work is what the next reviewer judges and what a pull request
        // shows. Without this the task keeps pointing at the head from its last
        // trip through review: the reviewer would judge stale work, or be held
        // back as having judged it.
        if commit.is_some() || issue.repo_id.is_none() {
            sqlx::query("update issues set current_run_id = ? where id = ?")
                .bind(run.id)
                .bind(issue.id)
                .execute(&self.db.pool)
                .await?;
        }
        Ok(())
    }

    async fn block_if_stalled(&self, issue_id: Uuid, agent_id: Uuid, next: &str) -> Result<()> {
        let issue = self.issue(issue_id).await?;
        if issue.status_enum() == IssueStatus::Blocked || issue.status_enum().is_terminal() {
            return Ok(());
        }
        let live: Option<(Uuid,)> = sqlx::query_as(
            "select id from runs where issue_id = ? and status in ('queued', 'running')",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?;
        if live.is_some() {
            return Ok(());
        }
        let finished: String = sqlx::query_scalar("select name from agents where id = ?")
            .bind(agent_id)
            .fetch_optional(&self.db.pool)
            .await?
            .unwrap_or_else(|| "The last agent".to_string());
        let next = next.trim().trim_start_matches('@');
        let judged = match (
            issue.current_run_id,
            self.agent_for_name(issue.workspace_id, Some(next)).await?,
        ) {
            (Some(head), Some(judge)) => sqlx::query_scalar::<_, String>(
                "select reviews.verdict from reviews join runs on runs.id = reviews.reviewer_run_id
                  where reviews.reviewed_run_id = ? and runs.agent_id = ?
                  order by reviews.created_at desc limit 1",
            )
            .bind(head)
            .bind(judge)
            .fetch_optional(&self.db.pool)
            .await?,
            _ => None,
        };
        let reason = match judged.as_deref() {
            Some("changes_requested") => format!(
                "{finished} finished without changing the work {next} already reviewed, so {next} has nothing new to judge and its change request is still open."
            ),
            Some(_) => format!(
                "{finished} finished without changing the work {next} already reviewed, so {next} has nothing new to judge."
            ),
            None => format!("The workflow names {next} next, but no turn started."),
        };
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!("{reason} Somebody has to look at it."),
            // Pinned, so the blocked task shows why it stopped instead of
            // waiting on a question nobody asked.
            true,
        )
        .await?;
        self.move_to(issue_id, IssueStatus::Blocked).await?;
        Ok(())
    }

    /// The pull request the work needs, carrying its newest head.
    ///
    /// A review that approves is the moment the work is ready for a person to read
    /// on GitHub, so approval opens the pull request even when the task stays in its
    /// column. Once it is open, every newer published head is pushed to the same
    /// pull request. The turn named is the newest one that published a head: a
    /// reviewer publishes none, and naming it asks the runner to push a branch that
    /// does not exist.
    async fn ensure_pull_request(&self, issue: &Issue) -> Result<()> {
        // A task with no repository has nothing to push and nowhere to open a
        // pull request; the transition is the whole handover.
        let Some(repo_id) = issue.repo_id else {
            return Ok(());
        };
        // One push at a time: a job pushes the head it was queued with, and its
        // completion asks again, so a head published meanwhile follows it.
        let pending: i64 = sqlx::query_scalar(
            "select count(*) from runner_jobs
              where issue_id = ? and kind = 'open_pr' and status in ('queued', 'running')",
        )
        .bind(issue.id)
        .fetch_one(&self.db.pool)
        .await?;
        if pending > 0 {
            return Ok(());
        }
        let pushed: Option<String> = sqlx::query_scalar(
            "select json_extract(payload, '$.run_id') from runner_jobs
              where issue_id = ? and kind = 'open_pr' and status = 'succeeded'
              order by created_at desc limit 1",
        )
        .bind(issue.id)
        .fetch_optional(&self.db.pool)
        .await?
        .flatten();
        let head: Option<Uuid> = sqlx::query_scalar(
            "select id from runs
              where issue_id = ? and status = 'succeeded' and head_bookmark is not null
              order by created_at desc limit 1",
        )
        .bind(issue.id)
        .fetch_optional(&self.db.pool)
        .await?;
        let Some(run_id) = head else {
            self.comment(
                issue.id,
                hulahoop_core::AuthorType::Server,
                None,
                "no turn published a head, so there is nothing to open a pull request from.",
                false,
            )
            .await?;
            return Ok(());
        };
        if pushed.as_deref() == Some(run_id.to_string().as_str()) {
            return Ok(());
        }
        self.queue_job(
            repo_id,
            Some(issue.id),
            "open_pr",
            serde_json::json!({ "run_id": run_id }),
        )
        .await?;
        Ok(())
    }

    /// The agent whose head became the pull request links it on the task, with
    /// what it did, so a person reading the thread finds the PR where the work
    /// was discussed. Posted once per pull request number.
    async fn announce_pull_request(
        &self,
        issue_id: Uuid,
        run_id: Option<Uuid>,
        number: i64,
        url: Option<&str>,
    ) -> Result<()> {
        let headline = match url {
            Some(url) => format!("Opened pull request #{number}: {url}"),
            None => format!("Opened pull request #{number}"),
        };
        let already: i64 = sqlx::query_scalar(
            "select count(*) from comments where issue_id = ? and body like ? || '%'",
        )
        .bind(issue_id)
        .bind(format!("Opened pull request #{number}"))
        .fetch_one(&self.db.pool)
        .await?;
        if already > 0 {
            return Ok(());
        }
        let run = match run_id {
            Some(id) => self.run(id).await.ok(),
            None => None,
        };
        let summary = run
            .as_ref()
            .and_then(|run| run.summary.as_deref())
            .map(str::trim)
            .filter(|summary| !summary.is_empty());
        let body = match summary {
            Some(summary) => format!("{headline}\n\n{summary}"),
            None => headline,
        };
        match run {
            Some(run) => {
                self.comment_on_run(
                    issue_id,
                    hulahoop_core::AuthorType::Agent,
                    Some(&run.agent_id.to_string()),
                    &body,
                    false,
                    Some(run.id),
                )
                .await?;
            }
            None => {
                self.comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &body,
                    false,
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn record_review(
        &self,
        issue: &Issue,
        run: &Run,
        payload: &RunCompletion,
    ) -> Result<String> {
        // A reviewer that says nothing reviewed nothing; treat silence as a
        // request for changes so the issue cannot advance on a missing verdict.
        let verdict = payload
            .verdict
            .clone()
            .unwrap_or_else(|| "changes_requested".to_string());
        let reviewed_run_id = self.run_under_review(issue, Some(run.id)).await?;

        sqlx::query(
            "insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at)
             values (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(issue.id)
        .bind(reviewed_run_id)
        .bind(run.id)
        .bind(&verdict)
        .bind(&payload.body)
        .bind(crate::db::now_rfc3339())
        .execute(&self.db.pool)
        .await?;

        // The pull request exists before the review does, so the verdict is posted
        // where a human reads it, not only inside Hulahoop.
        if let (Some(number), Some(repo_id)) = (issue.pr_number, issue.repo_id) {
            self.queue_job(
                repo_id,
                Some(issue.id),
                "review_pr",
                serde_json::json!({
                    "number": number,
                    "verdict": verdict,
                    "body": payload.body,
                }),
            )
            .await?;
        }

        if verdict == "approved" {
            // Approval is advice the human reads; it does not move the task, and it
            // does put the work where the person reads it: the pull request.
            self.ensure_pull_request(issue).await?;
        } else {
            self.comment_on_run(
                issue.id,
                hulahoop_core::AuthorType::Agent,
                Some(&run.agent_id.to_string()),
                &format!("Reviewer requested changes:\n\n{}", payload.body),
                false,
                Some(run.id),
            )
            .await?;
            let _ = self.transition(issue.id, IssueEvent::RequestChanges).await;
        }
        Ok(verdict)
    }

    /// Records what a runner job reported and applies what its kind changes: a
    /// fetch moves the repository's base revision, a pull request job stores the
    /// number it opened, and so on. A cleanup has nothing to record.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub async fn complete_job(
        &self,
        job_id: Uuid,
        payload: serde_json::Value,
        error: Option<String>,
    ) -> Result<()> {
        let job: RunnerJob = sqlx::query_as("select * from runner_jobs where id = ?")
            .bind(job_id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("job {job_id} not found"))?;

        let status = if error.is_some() {
            "failed"
        } else {
            "succeeded"
        };
        let mut tx = self.db.pool.begin().await?;
        let updated = sqlx::query("update runner_jobs set status = ?, result = ?, error = ?, finished_at = ? where id = ? and status = 'running'")
            .bind(status)
            .bind(payload.to_string())
            .bind(&error)
            .bind(crate::db::now_rfc3339())
            .bind(job_id)
            .execute(&mut *tx)
            .await?;
        if updated.rows_affected() == 0 {
            return Ok(());
        }
        if job.kind == "lumi" {
            let job_payload: serde_json::Value =
                serde_json::from_str(&job.payload).unwrap_or(serde_json::Value::Null);
            self.lumi_complete(job_id, &job_payload, &payload, error.as_deref(), &mut tx)
                .await?;
        }
        tx.commit().await?;

        match job.kind.as_str() {
            "fetch" => {
                if let (Some(revision), Some(job_repo)) = (
                    payload.get("base_revision").and_then(|v| v.as_str()),
                    job.repo_id,
                ) {
                    // A fetch never moves the base back. A remote that is
                    // behind the base the runner compared with keeps it, and so
                    // does a base that changed while the fetch ran (a landing
                    // recorded in between): the fetch only knew the older one.
                    let behind = payload
                        .get("behind")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let compared_with = payload
                        .get("compared_with")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    sqlx::query(
                        "update repos set base_revision = case
                           when ? or coalesce(base_revision, '') != ? then base_revision
                           else ? end,
                           fetched_at = ? where id = ?",
                    )
                    .bind(behind)
                    .bind(compared_with)
                    .bind(revision)
                    .bind(crate::db::now_rfc3339())
                    .bind(job_repo)
                    .execute(&self.db.pool)
                    .await?;
                    let readme = payload.get("readme_line").and_then(|v| v.as_str());
                    self.seed_description(job_repo, readme).await?;
                }
            }
            "land" => self.landed(&job, &payload, error.as_deref()).await?,
            "preflight" => {
                if let (Some(agent_id), Some(ok), Some(detail), Some(job_repo)) = (
                    payload
                        .get("agent_id")
                        .and_then(|v| v.as_str())
                        .and_then(|raw| Uuid::parse_str(raw).ok()),
                    payload.get("ok").and_then(|v| v.as_bool()),
                    payload.get("detail").and_then(|v| v.as_str()),
                    job.repo_id,
                ) {
                    sqlx::query(
                        "insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at)
                         values (?, ?, ?, ?, ?)
                         on conflict(agent_id, repo_id) do update set ok = excluded.ok, detail = excluded.detail, checked_at = excluded.checked_at",
                    )
                    .bind(agent_id)
                    .bind(job_repo)
                    .bind(ok)
                    .bind(detail)
                    .bind(crate::db::now_rfc3339())
                    .execute(&self.db.pool)
                    .await?;
                    // A task that was waiting on this probe can start now. Without
                    // this, an agent saved a minute after a task was planned leaves
                    // that task sitting in a status it is supposed to work.
                    if ok {
                        self.retry_owed_turns(job_repo, agent_id).await?;
                    }
                }
            }
            "open_pr" | "review_pr" | "watch_checks" if error.is_some() => {
                let error = error.as_deref().unwrap_or_default();
                if let (Some(issue_id), Some(body)) =
                    (job.issue_id, failed_github_job_comment(&job.kind, error))
                {
                    self.comment(
                        issue_id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &body,
                        false,
                    )
                    .await?;
                }
                if job.kind == "open_pr" {
                    self.request_pull_sync(job.repo_id);
                }
            }
            "open_pr" => {
                // The pull request exists on GitHub's side, so its number comes back
                // from the runner: without it the task cannot link the pull request a
                // person reads, and a merge has to fall back to the run's own head.
                if let (Some(number), Some(issue_id)) = (
                    payload.get("pr_number").and_then(|v| v.as_i64()),
                    job.issue_id,
                ) {
                    let before = self.issue(issue_id).await?.pr_number;
                    sqlx::query(
                        "update issues set pr_number = ?, pr_url = ?, pr_branch = ? where id = ?",
                    )
                    .bind(number)
                    .bind(payload.get("pr_url").and_then(|v| v.as_str()))
                    .bind(payload.get("pr_branch").and_then(|v| v.as_str()))
                    .bind(issue_id)
                    .execute(&self.db.pool)
                    .await?;
                    // A rework pushes to the same pull request; only a new one
                    // is news worth a comment.
                    if before != Some(number) {
                        let run_id = payload
                            .get("run_id")
                            .and_then(|v| v.as_str())
                            .and_then(|raw| Uuid::parse_str(raw).ok());
                        let url = payload.get("pr_url").and_then(|v| v.as_str());
                        self.announce_pull_request(issue_id, run_id, number, url)
                            .await?;
                    } else if let Some(repo_id) = job.repo_id {
                        // The rework answers whoever asked for changes; GitHub
                        // keeps their request in force until they review again.
                        if let Err(error) = self.ask_for_review_again(repo_id, number).await {
                            tracing::warn!(%issue_id, number, "asking for review again: {error:#}");
                        }
                    }
                    let issue = self.issue(issue_id).await?;
                    self.ensure_pull_request(&issue).await?;
                }
                // The pull request list should show the new or updated pull
                // request without waiting for the next scheduled sync.
                self.request_pull_sync(job.repo_id);
            }
            _ => {}
        }
        Ok(())
    }

    /// Records how a landing (a merge without a pull request) went. Once the
    /// remote has the merged head it becomes the repository's base, so the next
    /// task starts on top of it. A landing that failed leaves the base where it
    /// was and says why on the task, since the merge is then only in Hulahoop.
    async fn landed(
        &self,
        job: &RunnerJob,
        payload: &serde_json::Value,
        error: Option<&str>,
    ) -> Result<()> {
        let revision = payload.get("base_revision").and_then(|v| v.as_str());
        match (error, revision, job.repo_id) {
            (None, Some(revision), Some(repo_id)) => {
                sqlx::query("update repos set base_revision = ? where id = ?")
                    .bind(revision)
                    .bind(repo_id)
                    .execute(&self.db.pool)
                    .await?;
            }
            _ => {
                if let Some(issue_id) = job.issue_id {
                    let reason = error.unwrap_or("the runner reported no landed revision");
                    let mut body = format!(
                        "The merge could not be pushed to the repository: {reason}. \
                         The base branch there is unchanged; land the work by hand or rework the task."
                    );
                    if let Some(note) = error.and_then(missing_permission_note) {
                        body.push(' ');
                        body.push_str(&note);
                    }
                    self.comment(
                        issue_id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &body,
                        false,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    pub async fn claim_job(&self, lumi: bool) -> Result<Option<RunnerJob>> {
        let candidate: Option<RunnerJob> = sqlx::query_as(
            // A cleanup waits while a run of its task is still live or was just
            // cancelled, so a turn never loses its checkout halfway; and the
            // cleanup of a finished task waits for the task to be finished.
            // Forgetting a mirror waits for every live run of the repository,
            // whose checkouts are workspaces of it.
            "select * from runner_jobs where status = 'queued' and (kind = 'lumi') = ?
               and not (kind = 'forget_mirror' and exists (
                 select 1 from runs where runs.repo_id = runner_jobs.repo_id
                   and runs.status in ('queued', 'running')))
               and not (kind = 'cleanup' and (
                 exists (
                   select 1 from runs where runs.issue_id = runner_jobs.issue_id
                     and (runs.status in ('queued', 'running')
                       or (runs.status = 'cancelled' and runs.finished_at > ?)))
                 or (json_extract(payload, '$.reason') is not ?
                   and not exists (
                     select 1 from issues where issues.id = runner_jobs.issue_id
                       and issues.status in ('done', 'cancelled')))))
             order by created_at limit 1",
        )
        .bind(lumi)
        .bind((Utc::now() - chrono::Duration::seconds(CLEANUP_AFTER_CANCEL_SECS)).to_rfc3339())
        .bind(CLEANUP_MOVED)
        .fetch_optional(&self.db.pool)
        .await?;
        let Some(job) = candidate else {
            return Ok(None);
        };
        let updated = sqlx::query(
            "update runner_jobs set status = 'running', claimed_at = ? where id = ? and status = 'queued'",
        )
        .bind(crate::db::now_rfc3339())
        .bind(job.id)
        .execute(&self.db.pool)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(None);
        }
        sqlx::query_as::<_, RunnerJob>("select * from runner_jobs where id = ?")
            .bind(job.id)
            .fetch_optional(&self.db.pool)
            .await
            .map_err(Into::into)
    }

    // ------------------------------------------------------------ housekeeping

    /// A crashed runner cannot acknowledge its claimed question. Allow the
    /// harness's ten-minute wall clock plus two minutes for setup and transport.
    pub async fn reap_lumi_jobs(&self) -> Result<()> {
        let cutoff = (Utc::now() - chrono::Duration::minutes(12)).to_rfc3339();
        let stale: Vec<(Uuid,)> = sqlx::query_as(
            "select id from runner_jobs where kind = 'lumi' and status = 'running' and claimed_at < ?",
        )
        .bind(cutoff)
        .fetch_all(&self.db.pool)
        .await?;
        for (id,) in stale {
            self.complete_job(
                id,
                serde_json::Value::Null,
                Some("the runner stopped before Lumi finished answering".into()),
            )
            .await?;
        }
        Ok(())
    }

    /// A runner that stops heartbeating leaves runs `running` forever. The server
    /// is the one process that sees every heartbeat, so it declares them dead.
    pub async fn reap_dead_runs(&self) -> Result<Vec<Run>> {
        let threshold = Utc::now() - chrono::Duration::seconds(hulahoop_core::HEARTBEAT_DEAD_SECS);
        let dead: Vec<Run> = sqlx::query_as(
            "select * from runs where status = 'running' and (last_heartbeat_at is null or last_heartbeat_at < ?)",
        )
        .bind(threshold.to_rfc3339())
        .fetch_all(&self.db.pool)
        .await?;
        for run in &dead {
            if let Some(pgid) = run.pgid {
                kill_process_group(pgid as i32);
            }
            // A runner that died after streaming its transcript still spent what
            // the stream says, so the row carries those tokens rather than zero.
            let usage = self.run_usage(run, None).await;
            let (tokens_in, tokens_out) = (usage.input_total(), usage.output);
            sqlx::query("update runs set status = 'failed', finished_at = ?, error = 'the runner stopped heartbeating, so the run was declared dead', tokens_in = ?, tokens_out = ? where id = ?")
                .bind(crate::db::now_rfc3339())
                .bind(tokens_in)
                .bind(tokens_out)
                .bind(run.id)
                .execute(&self.db.pool)
                .await?;
            persist_run_metrics(
                &self.db,
                run,
                &usage,
                Some("the runner stopped heartbeating"),
            )
            .await?;
            self.publish_diff(run.id);
        }
        Ok(dead)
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
    sqlx::query(
        "insert into run_turn_results (run_id, verdict, question, updated_at) values (?, ?, ?, ?)",
    )
    .bind(run)
    .bind(verdict)
    .bind(question)
    .bind(crate::db::now_rfc3339())
    .execute(&engine.db.pool)
    .await
    .unwrap();
}

#[cfg(test)]
async fn spent_tokens(artifact_dir: &std::path::Path, tail: Option<&str>) -> (i64, i64) {
    let usage = spent_metrics(artifact_dir, tail, Vec::new()).await;
    (usage.input_total(), usage.output)
}

/// The peak hours OpenCode Go publishes, as last read.
#[derive(Default)]
struct PeakHours {
    read_at: Option<std::time::Instant>,
    by_model: HashMap<String, Vec<hulahoop_core::pricing::Peak>>,
}

/// How long the published peak hours are believed before they are read again.
const PEAK_HOURS_FRESH_FOR: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// `HULAHOOP_OPENCODE_MODELS` moves it; a test engine reads nothing unless
/// the test says where.
fn opencode_models_url() -> String {
    if cfg!(test) {
        return String::new();
    }
    std::env::var("HULAHOOP_OPENCODE_MODELS")
        .unwrap_or_else(|_| "https://opencode.ai/inference/go/v1/models".to_string())
}

impl Engine {
    /// The hours at which `model` costs more than its list price. Only
    /// OpenCode Go publishes any; every other model has none. The list is
    /// public, read at most every few hours, and a read that fails leaves the
    /// last answer standing: a cost is then counted at list price, as before.
    pub(crate) async fn peak_hours(&self, model: &str) -> Vec<hulahoop_core::pricing::Peak> {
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
            peaks.read_at = Some(std::time::Instant::now());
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
    pub(crate) async fn run_usage(
        &self,
        run: &Run,
        tail: Option<&str>,
    ) -> hulahoop_core::usage::Metrics {
        let peaks = self.peak_hours(&run.model).await;
        spent_metrics(std::path::Path::new(&run.artifact_dir), tail, peaks).await
    }
}

async fn read_peak_hours(url: &str) -> Result<HashMap<String, Vec<hulahoop_core::pricing::Peak>>> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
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
        let peaks = hulahoop_core::pricing::peaks(cost);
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
async fn spent_metrics(
    artifact_dir: &std::path::Path,
    tail: Option<&str>,
    peaks: Vec<hulahoop_core::pricing::Peak>,
) -> hulahoop_core::usage::Metrics {
    let written = tokio::fs::read_to_string(artifact_dir.join("agent.jsonl"))
        .await
        .unwrap_or_default();
    let stream = if written.trim().is_empty() {
        tail.unwrap_or_default().to_string()
    } else {
        written
    };
    tokio::task::spawn_blocking(move || {
        if peaks.is_empty() {
            hulahoop_core::usage::metrics(&stream)
        } else {
            hulahoop_core::usage::metrics_priced(&stream, &|_, at| {
                hulahoop_core::pricing::factor_at(&peaks, at)
            })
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
    usage: &hulahoop_core::usage::Metrics,
    rates: Option<(f64, f64)>,
    list: Option<crate::models::ListPrice>,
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
    usage: &hulahoop_core::usage::Metrics,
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
    let list = crate::models::list_price(actual_model.as_deref().unwrap_or(&run.model));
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
    let failure = error.map(|error| {
        // Only the reason itself: the agent's last output follows it, and a word
        // like "artifact" or "model" in there says nothing about why it stopped.
        let reason = error.lines().next().unwrap_or_default();
        // First: the runner's reason may itself say the endpoint timed out,
        // and a run stopped before its agent started is the host's failure.
        // The phrase is `hulahoop_runner::tools::UNREACHABLE`.
        if reason.contains("could not reach Hulahoop's tools") {
            "runner"
        } else if reason.contains("timed out") {
            "timeout"
        } else if reason.contains("heartbeating")
            || reason.contains("host ran out of memory")
            || reason.contains("the server could not finish this run")
        {
            "runner"
        } else if reason.contains("frozen test") {
            "frozen_tests"
        } else if reason.contains("provider") || reason.contains("model") {
            "provider"
        } else if reason.contains("artifact") {
            "artifact_limit"
        } else {
            "other"
        }
    });
    sqlx::query("update runs set tokens_in = ?, tokens_out = ?, cache_read_tokens = ?, cache_write_tokens = ?, model_turns = ?, tool_calls = ?, actual_model = ?, api_equivalent_usd = ?, actual_cost_usd = ?, cost_source = ?, failure_category = ? where id = ?")
        .bind(usage.input_total()).bind(usage.output)
        .bind(usage.measured.then_some(usage.cache_read.unwrap_or(0)))
        .bind(usage.measured.then_some(usage.cache_write.unwrap_or(0)))
        .bind(usage.turns).bind(usage.tool_calls).bind(&actual_model)
        .bind(cost).bind(cash).bind(source).bind(failure).bind(run.id)
        .execute(&db.pool).await?;
    Ok(())
}

/// A run's turn results recorded through MCP, read when the turn ends.
#[derive(Debug, Clone, Default, serde::Serialize, sqlx::FromRow)]
pub struct TurnResult {
    pub verdict: Option<String>,
    pub question: Option<String>,
    pub commit_title: Option<String>,
    /// The repository the turn chose through `choose_repository`.
    pub repo_id: Option<Uuid>,
    pub repo_reason: Option<String>,
    /// The other repositories the turn listed through `choose_repository`,
    /// as JSON; applied with the repository choice (see `splits.rs`).
    pub split: Option<String>,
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
    #[serde(default)]
    pub diff: String,
    #[serde(default)]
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
    #[serde(default)]
    pub body: String,
    /// The runner asked the turn once more, in the same session, to make the
    /// tool call it owed.
    #[serde(default)]
    pub reminded: bool,
    /// The text of `plan.md` the turn left in its artifact directory.
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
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
}

/// Twelve characters of a revision, which is what a human reads in a comment.
/// The prompt files are embedded so a run never depends on the checkout's
/// contents, and the revision is a hash of exactly what was sent.
/// How much of a closing message is kept. Enough for a plan; small enough that a
/// runaway transcript cannot become the task's record.
const SUMMARY_CHARS: usize = 8_000;

#[cfg(test)]
mod tests;
