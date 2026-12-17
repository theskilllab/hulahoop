//! Row types. Each struct is both the `sqlx` decode target and the GraphQL
//! object, so a column and its field can never drift apart silently.

use crate::db;
use crate::engine::Engine;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_core::StopKind;
use uuid::Uuid;

mod repo_names;
mod room;

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    /// What an issue is called when it belongs to no project.
    pub default_prefix: String,
    /// The harness and model Lumi answers with. Null means Lumi is not set up.
    pub lumi_harness: Option<String>,
    pub lumi_model: Option<String>,
    pub created_at: DateTime<Utc>,
    /// The IANA zone routines keep time in; null reads as UTC.
    pub time_zone: Option<String>,
}

/// One turn of the Lumi conversation. A `user` row is the question; a `lumi`
/// row is the answer; what Lumi did while answering is the record of its tool calls.
// `complex` lets `gql/lumi.rs` add what Lumi is reading and its sources.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct LumiMessage {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub role: String,
    pub body: String,
    /// What the asker was looking at, e.g. "Task HUL-3".
    pub context: Option<String>,
    /// JSON: `{title, items:[{group, text, action, args}]}`, what Lumi proposed
    /// before it acted by itself. Nothing reads it to act.
    pub proposal: Option<String>,
    /// `applied` or `dismissed` for an old proposal; null when there is none.
    /// Nothing reads it to act.
    pub proposal_state: Option<String>,
    pub created_at: DateTime<Utc>,
    /// Who asked, on a question row; null on a reply or once they are gone.
    pub asked_by: Option<Uuid>,
    /// On a question row: the job that answers it.
    #[graphql(skip)]
    pub answer_job_id: Option<Uuid>,
    /// On a reply row: the job that wrote it.
    #[graphql(skip)]
    pub job_id: Option<Uuid>,
    /// On a reply row: Lumi's quick replies, as a JSON array of strings.
    #[graphql(skip)]
    pub chips: Option<String>,
    /// On a reply row: what Lumi chose not to do, as a JSON array of
    /// `{task, reason}`.
    #[graphql(skip)]
    pub skipped: Option<String>,
    /// On a routine's report: the routine, kept after it is deleted.
    pub routine_id: Option<Uuid>,
    /// On a routine's report: its title, the routine's name and the day.
    pub title: Option<String>,
}

// `complex` lets the resolvers in `gql.rs` add the nested reads to this object.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Project {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    /// `BAL` in `BAL-15`. Unique per workspace, uppercase. Null for a project
    /// made before prefixes were required; read `key_prefix` instead.
    #[graphql(skip)]
    pub prefix: Option<String>,
    /// One of the eight palette colours, as `#rrggbb`.
    pub color: String,
    pub created_at: DateTime<Utc>,
}

impl Project {
    /// The prefix this project's task keys carry: the stored one, else the one its name suggests.
    pub fn key_prefix(&self) -> String {
        self.prefix
            .clone()
            .unwrap_or_else(|| Engine::derive_prefix(&self.name))
    }
}

// `complex` lets `gql/repository.rs` add who set the recorded values.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Repo {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    /// The url Hulahoop clones the repository from into its own mirror. A
    /// pull request needs it to be a GitHub one.
    pub remote_url: Option<String>,
    pub vcs: String,
    pub base_revision: Option<String>,
    pub base_bookmark: String,
    pub contract: String,
    pub contract_version: String,
    pub fetched_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// One line that tells agents what the repository is for. `None` until a
    /// fetch seeds it or a person writes one.
    pub description: Option<String>,
    /// How a run gets the repository's tools, by the name of the runner's
    /// environment (`flake`, `host`). `None` until the first run records the
    /// one it found at the checkout.
    pub environment: Option<String>,
    /// The shell text a run executes before the agent starts, inside the
    /// environment. Empty: there is none.
    pub setup_command: String,
    /// The shell text a run executes on the tree after the agent ends, inside
    /// the environment. Empty: there is none.
    pub format_command: String,
    /// The repository-relative files the two commands depend on, one per
    /// line, as whoever recorded the commands named them. Hulahoop does not
    /// read the commands to guess them.
    #[graphql(skip)]
    pub command_files: String,
    /// When the commands were recorded; `None` while they never were, which
    /// is not the same as recorded empty.
    #[graphql(skip)]
    pub commands_recorded_at: Option<DateTime<Utc>>,
    /// Names of variables a run of a `host` repository gets, each pointing
    /// at a folder of its own in the repository's cache; one per line.
    pub cache_variables: String,
    /// When the repository's onboarding run finished. While `None`, only its
    /// onboarding task starts runs in it.
    pub onboarded_at: Option<DateTime<Utc>>,
    /// Whether the base revision had no files at the last fetch. While it is
    /// set the repository has nothing to onboard, and its tasks may start.
    pub base_empty: bool,
}

impl Repo {
    /// The files the recorded commands depend on: a run that changes one is
    /// flagged for the person approving it.
    pub fn gated_files(&self) -> Vec<String> {
        self.command_files
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(String::from)
            .collect()
    }
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Agent {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub adapter: String,
    pub model: String,
    /// How this agent should behave, written by the person who knows it best.
    pub agents_md: String,
    /// Which connector this agent authenticates with, where its harness offers a
    /// choice: `claude-sub` or `claude-api`. Empty means "whichever is connected".
    pub connector: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A skill is reusable knowledge, kept in one place and attached to agents that
/// need it: a convention, a checklist, a house rule with the story behind it.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct Skill {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub description: String,
    /// The whole `SKILL.md`, front matter included.
    pub source: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct AgentPreflight {
    pub agent_id: Uuid,
    pub repo_id: Uuid,
    pub ok: bool,
    pub detail: String,
    pub checked_at: DateTime<Utc>,
}

/// A person on a workspace, joined with their row in `users` so the UI can name
/// them. Local mode has exactly one.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct WorkspaceMember {
    pub user_id: Uuid,
    pub name: String,
    pub email: Option<String>,
    pub role: String,
}

/// The signed-in user and their role in the server's workspace.
#[derive(Debug, Clone, serde::Serialize, SimpleObject)]
pub struct Me {
    pub id: Uuid,
    pub name: String,
    pub email: Option<String>,
    pub role: String,
}

/// A personal API token as listed: never its value, which is shown once.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct ApiToken {
    pub id: Uuid,
    pub name: String,
    pub created_at: String,
}

/// A freshly created personal API token with its value, shown only this once.
#[derive(Debug, Clone, serde::Serialize, SimpleObject)]
pub struct CreatedApiToken {
    pub id: Uuid,
    pub token: String,
}

/// One status move on a task and who made it (`null`: the server itself).
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct IssueEventEntry {
    pub kind: String,
    pub from_status: Option<String>,
    pub to_status: Option<String>,
    pub actor: Option<String>,
    pub created_at: String,
}

// `complex` lets the resolvers in `gql.rs` add the nested reads to this object.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Issue {
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// Null when the issue is planning work that belongs to no project yet.
    pub project_id: Option<Uuid>,
    /// Null for a task with no repository: its runs work in an empty scratch
    /// directory and never merge.
    pub repo_id: Option<Uuid>,
    pub milestone_id: Option<Uuid>,
    /// The number inside its project (or workspace, when it has no project).
    pub number: i64,
    /// `BAL-15`. Stored, not derived, so a renamed prefix is a deliberate rewrite.
    #[graphql(name = "key")]
    pub issue_key: String,
    pub title: String,
    pub body: String,
    pub status: String,
    pub priority: String,
    pub status_before_blocked: Option<String>,
    pub pinned_comment_id: Option<Uuid>,
    pub run_cap_cleared_at: Option<DateTime<Utc>>,
    pub attempt: i64,
    pub run_count: i64,
    pub current_run_id: Option<Uuid>,
    /// Agents still owed a turn in this status, in the workflow's order, plus the
    /// ones already served and how many turns the status has taken.
    pub turn_queue: String,
    pub turn_served: String,
    pub turns_used: i64,
    /// The returns carried out in this status, as a JSON list of
    /// `"<from agent id>><to agent id>"`: the same pair returns once per stay.
    #[graphql(skip)]
    pub turn_returns: String,
    pub merge_revision: Option<String>,
    pub merged_at: Option<DateTime<Utc>>,
    pub pr_url: Option<String>,
    pub pr_number: Option<i64>,
    pub pr_branch: Option<String>,
    /// The branch an agent named for the pull request, before it is opened.
    #[graphql(skip)]
    pub branch_name: Option<String>,
    /// The pull request's title an agent gave; `None` means the task's title.
    #[graphql(skip)]
    pub pr_title: Option<String>,
    /// The pull request's description an agent gave; `None` means the
    /// run's summary followed by the reviewer's verdict.
    #[graphql(skip)]
    pub pr_description: Option<String>,
    pub abandon_reason: Option<String>,
    /// A calendar day, `YYYY-MM-DD`. Informational: nothing is scheduled on it.
    pub due_date: Option<String>,
    /// `human` or `agent`; read through the `assignee` resolver, which names
    /// whoever it is. Never consulted by dispatch.
    #[graphql(skip)]
    pub assignee_type: Option<String>,
    /// The agent's uuid for an agent; null for the local human.
    #[graphql(skip)]
    pub assignee_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// The repository this task onboards; `None` for every other task. Such a
    /// task is run outside the workflow document.
    #[graphql(skip)]
    pub onboards_repo_id: Option<Uuid>,
    /// A person's judgement that the description is good enough to work
    /// from. A marker: nothing is enforced by it.
    pub ready: bool,
    /// Lumi's open question on this task, a comment; `None` when none waits.
    /// Read through the `lumiQuestion` resolver.
    #[graphql(skip)]
    pub lumi_question_id: Option<Uuid>,
    /// When the piece of work this task heads entered the queue's line (RFC
    /// 3339); `None` for a sub-task, which stands at its parent's place, and
    /// for a task with no run since it was last put in Backlog.
    #[graphql(skip)]
    pub line_entered_at: Option<String>,
}

impl Issue {
    /// Typed view of the `status` column. The name carries a suffix because
    /// async-graphql generates a `status()` accessor for the exposed field.
    pub fn status_enum(&self) -> hulahoop_core::IssueStatus {
        hulahoop_core::IssueStatus::parse(&self.status)
            .unwrap_or(hulahoop_core::IssueStatus::Backlog)
    }

    /// Lumi's question waiting on this task. A finished task offers none,
    /// even when one was left open on it.
    pub fn open_lumi_question(&self) -> Option<Uuid> {
        self.lumi_question_id
            .filter(|_| !self.status_enum().is_terminal())
    }
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Run {
    pub id: Uuid,
    pub issue_id: Uuid,
    /// Null when the task has no repository.
    pub repo_id: Option<Uuid>,
    pub agent_id: Uuid,
    pub attempt: i64,
    /// The agent's closing message: the only record of what it decided, and the
    /// next turn of a status reads it as `parent`.
    pub summary: Option<String>,
    pub base_bookmark: String,
    pub base_revision: Option<String>,
    pub head_revision: Option<String>,
    pub head_bookmark: Option<String>,
    /// Lines the run's head adds and removes against the task's base. Null
    /// when the run published no head, or ran before the count was kept.
    pub additions: Option<i64>,
    pub deletions: Option<i64>,
    pub candidate_bookmark: Option<String>,
    #[graphql(skip)]
    pub changed_paths: String,
    pub parent_run_id: Option<Uuid>,
    pub runner_id: Option<String>,
    pub claimed_at: Option<DateTime<Utc>>,
    pub last_heartbeat_at: Option<DateTime<Utc>>,
    pub pid: Option<i64>,
    pub pgid: Option<i64>,
    pub toolchain_lock: Option<String>,
    pub prompt_revision: String,
    pub sandbox: String,
    #[graphql(skip)]
    pub env_keys: String,
    pub artifact_dir: String,
    /// The hash `approveIssue` compares, so the desktop can show what was reviewed.
    pub diff_sha: Option<String>,
    /// The identity the commit carries. `None` means the run never produced one,
    /// or produced it before the loop could name itself.
    pub commit_name: Option<String>,
    pub commit_email: Option<String>,
    /// The model this run was given, frozen at spawn: the agent's model may
    /// change later and a cost report must not rewrite history.
    pub model: String,
    /// Frozen execution context and measured effort; legacy rows remain unknown.
    pub adapter_snapshot: Option<String>,
    /// The connector a run used once claimed (none for the host login); the
    /// agent's choice until then.
    pub connector_id: Option<String>,
    /// The connector the agent chose when the run was queued, which a re-claim
    /// resolves again.
    #[graphql(skip)]
    pub chosen_connector: Option<String>,
    pub billing_source: Option<String>,
    /// What the run started with: a connector's name or `host login`.
    /// Recorded at claim, so a run that quietly fell back to the host login
    /// says so.
    pub credential_source: Option<String>,
    pub actual_model: Option<String>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub model_turns: Option<i64>,
    pub tool_calls: Option<i64>,
    pub api_equivalent_usd: Option<f64>,
    pub actual_cost_usd: Option<f64>,
    pub cost_source: Option<String>,
    pub failure_category: Option<String>,
    pub price_in_per_million: Option<f64>,
    pub price_out_per_million: Option<f64>,
    /// Where the loop opened a pull request for this run, when it did.
    pub pr_url: Option<String>,
    pub pr_number: Option<i64>,
    pub pr_branch: Option<String>,
    #[graphql(skip)]
    pub flags: String,
    pub status: String,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub exit_code: Option<i64>,
    pub error: Option<String>,
    /// Summed over the run's finished messages, from the usage its adapter
    /// writes into the transcript. A stream that reports none spends zero.
    pub tokens_in: i64,
    pub tokens_out: i64,
    /// The highest memory the run's process group held at once, as the runner
    /// sampled it. Null for runs from before it measured.
    pub peak_memory_bytes: Option<i64>,
    /// Cores the run kept busy on average: CPU seconds over wall seconds.
    pub cpu_cores: Option<f64>,
    /// How much the run's checkout grew, never below zero. A task's first run
    /// counts the whole fresh checkout.
    pub disk_growth_bytes: Option<i64>,
    /// Why a queued run has not started yet, as a short sentence; null once
    /// it is claimed.
    pub wait_reason: Option<String>,
    /// The figures behind `wait_reason`, for a tooltip; null when the reason
    /// has none.
    pub wait_detail: Option<String>,
    /// What the server answered to a report of the run's end it could not
    /// read, while the run was still running.
    #[graphql(skip)]
    pub report_refused: Option<String>,
    /// A run held in the queue: no runner claims it before this time.
    #[graphql(skip)]
    pub not_before: Option<String>,
    /// The least memory the run is admitted with, above its prediction.
    #[graphql(skip)]
    pub memory_floor_bytes: Option<i64>,
    /// Why the run stopped, a [`StopKind`] name; null for a run that
    /// succeeded, was cancelled, or ended for a reason no kind names.
    #[graphql(skip)]
    pub stop_kind: Option<String>,
    /// The memory a run started light reserves until it is given build room;
    /// null for a run that started with its whole predicted need.
    #[graphql(skip)]
    pub allowance_bytes: Option<i64>,
    /// When the light run asked for build room.
    #[graphql(skip)]
    pub room_asked_at: Option<DateTime<Utc>>,
    /// When the claim granted it, and how much memory it granted.
    #[graphql(skip)]
    pub room_granted_at: Option<DateTime<Utc>>,
    #[graphql(skip)]
    pub room_memory_bytes: Option<i64>,
    /// The person's comment that started this run, when one did: the agent's
    /// first words are shown on the task as a reply to it.
    #[graphql(skip)]
    pub reply_to_comment_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

impl Run {
    /// Whether the run is held in the queue until after `now`.
    pub fn held_at(&self, now: DateTime<Utc>) -> bool {
        self.not_before
            .as_deref()
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .is_some_and(|at| at > now)
    }

    /// Why the run stopped, when its stored kind is one this build knows.
    pub fn stop(&self) -> Option<StopKind> {
        self.stop_kind.as_deref().and_then(StopKind::parse)
    }

    pub fn status_enum(&self) -> hulahoop_core::RunStatus {
        hulahoop_core::RunStatus::parse(&self.status).unwrap_or(hulahoop_core::RunStatus::Queued)
    }

    pub fn flags_enum(&self) -> Vec<hulahoop_core::RunFlag> {
        db::json_list_of_flags(&self.flags)
    }
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct Review {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub reviewed_run_id: Uuid,
    pub reviewer_run_id: Option<Uuid>,
    pub verdict: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Comment {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub author_type: String,
    pub author_id: Option<String>,
    pub body: String,
    pub pinned: bool,
    /// The run that wrote this comment, when an agent wrote it during a run.
    pub run_id: Option<Uuid>,
    /// The question or blocked reason this comment answers, when it resumed the task.
    pub answers_comment_id: Option<Uuid>,
    /// JSON `[{type, id, name}]`; read through the `mentions` resolver.
    #[graphql(skip)]
    pub mentions: String,
    pub created_at: DateTime<Utc>,
    /// The comment this one replies to: an agent's first words of a turn that
    /// comment started.
    pub replies_to_comment_id: Option<Uuid>,
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Approval {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub run_id: Uuid,
    pub head_revision: String,
    pub diff_sha: String,
    pub landing_bookmark: Option<String>,
    #[graphql(skip)]
    pub acknowledged_flags: String,
    pub approved_by: Uuid,
    pub voided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Runner work that is not an agent turn: preflight probes, fetches, pull
/// request chores, Lumi answers and checkout cleanups.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct RunnerJob {
    pub id: Uuid,
    /// Null for jobs that touch no repository, such as Lumi questions about a
    /// repo-less workspace.
    pub repo_id: Option<Uuid>,
    pub issue_id: Option<Uuid>,
    pub kind: String,
    pub payload: String,
    pub status: String,
    pub result: Option<String>,
    pub error: Option<String>,
    pub claimed_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// What the connections screen shows. The credentials themselves never leave the
/// server, so the object carries the facts a user can act on: which provider
/// this is, whether the stored credential still works, and which app it names.
#[derive(Debug, Clone, serde::Serialize, SimpleObject)]
pub struct Connection {
    /// The screen's id for this entry: `github`, `claude-sub`, `codex-sub`, `pi`, …
    pub id: String,
    pub provider: String,
    pub kind: String,
    /// `Source control` or `Agent access`.
    pub group: String,
    pub name: String,
    pub icon: String,
    pub desc: String,
    /// The line under the description: what connecting this makes possible.
    pub enables: String,
    pub connected: bool,
    pub app_id: Option<String>,
    pub label: Option<String>,
    pub connected_at: Option<DateTime<Utc>>,
    /// The plans a person can say they are on; empty for entries without plans.
    /// Names only: a price belongs to Cost control, not to this screen.
    pub plans: Vec<ConnectorPlan>,
    /// The plan chosen, by id.
    pub plan: Option<String>,
    /// The harnesses this entry can power (`claude_code`, `pi`), from the
    /// server's own table, so a screen never keeps a copy that drifts.
    pub harnesses: Vec<String>,
}

/// One plan a subscription entry offers.
#[derive(Debug, Clone, serde::Serialize, SimpleObject)]
pub struct ConnectorPlan {
    pub id: String,
    pub name: String,
}

/// The stored row: the credentials as vault ciphertext, never as plaintext.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ConnectorRow {
    pub id: Uuid,
    pub provider: String,
    pub kind: String,
    /// Sealed JSON. The fields inside are sealed one by one, so opening a connector
    /// never requires opening all of it: the app id is public, the key is not.
    pub secret_ciphertext: String,
    pub label: Option<String>,
    /// The plan the person said they are on, from the entry's catalogue.
    pub plan: Option<String>,
    /// Bumped each time the secret is replaced in place (a refreshed login),
    /// so a live run can tell that its copy is out of date.
    pub login_version: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct Milestone {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: String,
    pub body: String,
    pub status: String,
    pub target_date: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Artifact {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub project_id: Option<Uuid>,
    pub milestone_id: Option<Uuid>,
    pub title: String,
    /// The task this artifact belongs to, when it belongs to one.
    pub issue_id: Option<Uuid>,
    /// `plan`, `spec`, `report`, `notes` or `file`.
    #[graphql(name = "type")]
    pub artifact_type: String,
    /// Markdown body; empty for a plain file.
    pub content: String,
    /// The person or agent who wrote it.
    pub author: String,
    pub author_is_agent: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One file held by an artifact. A migrated file shares its artifact's id.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct ArtifactFile {
    pub id: Uuid,
    pub artifact_id: Uuid,
    pub filename: String,
    pub mime: String,
    pub size: i64,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
}

/// Which agents carry one skill. The library shows this so a person can see where
/// a piece of knowledge is already loaded before writing another.
#[derive(async_graphql::SimpleObject, Clone)]
pub struct SkillUsage {
    pub skill_id: Uuid,
    pub agent_ids: Vec<Uuid>,
    pub agent_names: Vec<String>,
}

/// One MCP `tools/call`, as `mcpCalls` shows it.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct McpCall {
    pub id: Uuid,
    pub run_id: Option<Uuid>,
    pub issue_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    /// `run`, `person` or `lumi`.
    pub caller: String,
    pub tool: String,
    /// The call's arguments as JSON, cut to 4096 bytes.
    pub arguments: String,
    pub ok: bool,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// A memory as the desktop shows it, with the key of the task it came from.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
pub struct Memory {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub scope: String,
    /// The project id for `project`, the repository id for `repository`, a
    /// name for `agent` and `person`.
    pub scope_ref: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub source_issue_id: Option<Uuid>,
    pub source_issue_key: Option<String>,
    pub source_run_id: Option<Uuid>,
    pub author: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub use_count: i64,
    pub replaced_by: Option<Uuid>,
    pub archived_at: Option<DateTime<Utc>>,
    /// The one person who can see this note; none for a shared one.
    pub private_to: Option<Uuid>,
}
