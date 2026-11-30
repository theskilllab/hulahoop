//! Domain vocabulary shared by the server, the runner, and the CLI.
//!
//! The state machine in this module is the only authority on issue status: the
//! server calls [`next`] for every transition, so a client cannot skip the gate.

pub mod contract;
pub mod credential;
pub mod diff;
pub mod junit;
pub mod memory;
pub mod pricing;
pub mod runspec;
pub mod transcript;
pub mod usage;
pub mod workflow;

use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// Recorded in `repos.contract_version` and shown in the migration message.
pub const CONTRACT_VERSION: &str = "26.11";

/// Default caps. Every one of these is a constant in code, never a setting.
pub const HEARTBEAT_INTERVAL_SECS: i64 = 5;
pub const HEARTBEAT_DEAD_SECS: i64 = 30;
/// One agent turn. A careful review (tests, lint, reading the prototype) on a
/// slower model ran past 30 minutes without being stuck, so the cap is generous;
/// a hung agent is still stopped, just later.
pub const AGENT_WALL_CLOCK_MINUTES: i64 = 120;
pub const SETUP_WALL_CLOCK_MINUTES: i64 = 20;
/// A Lumi answer is one model call, not a work session.
pub const LUMI_WALL_CLOCK_MINUTES: i64 = 10;
pub const RUNS_PER_ISSUE: i64 = 12;
pub const ARTIFACT_LIMIT_BYTES: u64 = 500 * 1024 * 1024;
pub const DIFF_LINE_LIMIT: i64 = 2000;
pub const LOG_ROTATE_BYTES: u64 = 50 * 1024 * 1024;
pub const GRAPHQL_TIMEOUT_SECS: i64 = 30;
pub const SQLITE_BUSY_TIMEOUT_MS: i64 = 5000;
/// How often a runner recomputes the working diff of a live run, so a person
/// watching it sees the work move without the runner diffing on every line.
pub const LIVE_DIFF_INTERVAL_SECS: u64 = 10;
/// How long one live diff may take before that tick is given up.
pub const LIVE_DIFF_TIMEOUT_SECS: u64 = 20;

/// Where GitHub's REST API lives. Both the server and the runner talk to it, and
/// a test points both at a local fake through `HULAHOOP_GITHUB_API` instead.
pub const GITHUB_API_ENV: &str = "HULAHOOP_GITHUB_API";
pub const DEFAULT_GITHUB_API: &str = "https://api.github.com";

/// The GitHub API base URL, without a trailing slash: the environment's choice
/// when it names one, otherwise GitHub itself.
pub fn github_api() -> String {
    std::env::var(GITHUB_API_ENV)
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_GITHUB_API.to_string())
}

/// The largest live diff a runner sends. The final diff is the whole one; this
/// only keeps a run that rewrote a lockfile from posting megabytes every tick.
pub const LIVE_DIFF_BYTE_LIMIT: usize = 1024 * 1024;

/// The largest request body the server takes for a live diff: the cap above,
/// with room for the JSON escaping a patch picks up on the way.
pub const LIVE_DIFF_BODY_LIMIT: usize = 4 * LIVE_DIFF_BYTE_LIMIT;

/// A patch cut to at most `limit` bytes at a `diff --git` file boundary, so
/// what is shown is whole files and never half a hunk. A first file larger
/// than the limit on its own is cut at the last line that fits.
pub fn cap_patch(patch: &str, limit: usize) -> String {
    if patch.len() <= limit {
        return patch.to_string();
    }
    const FILE: &str = "\ndiff --git ";
    let window = &patch[..floor_char_boundary(patch, limit + FILE.len())];
    let boundary = window
        .match_indices(FILE)
        .map(|(index, _)| index + 1)
        .filter(|end| *end <= limit)
        .last();
    match boundary {
        Some(end) => patch[..end].to_string(),
        None => match patch[..floor_char_boundary(patch, limit)].rfind('\n') {
            Some(index) => patch[..=index].to_string(),
            None => String::new(),
        },
    }
}

/// The longest free text (closing message, error, question, transcript) a
/// runner puts in a completion. The server keeps far less of the closing message.
pub const COMPLETION_TEXT_LIMIT: usize = 64 * 1024;

/// The longest plan a completion carries.
pub const COMPLETION_PLAN_LIMIT: usize = 256 * 1024;

/// The longest final diff a completion carries, cut at a file boundary.
pub const COMPLETION_DIFF_LIMIT: usize = 8 * 1024 * 1024;

/// The most changed paths a completion lists.
pub const COMPLETION_PATHS_LIMIT: usize = 5000;

/// The largest request body the completion route takes: twice the trimmed worst
/// case, for the JSON escaping a patch picks up on the way. Not unbounded, so
/// a body cannot fill the server's memory.
pub const COMPLETION_BODY_LIMIT: usize = 32 * 1024 * 1024;

/// `text` cut to `limit` bytes, keeping the start, plus a one-line note saying
/// how much was dropped. Text within the limit is returned as it is.
pub fn trim_text(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let keep = floor_char_boundary(text, limit);
    format!("{}\n\n{}", &text[..keep], dropped_note(text.len() - keep))
}

/// Like [`trim_text`], but keeping the end: for an error or a transcript,
/// where what happened last matters most.
pub fn trim_tail(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut start = text.len() - limit;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("{}\n\n{}", dropped_note(start), &text[start..])
}

fn dropped_note(bytes: usize) -> String {
    format!("[… {bytes} bytes dropped]")
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $s),+
                }
            }

            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($s => Some($name::$variant)),+,
                    _ => None,
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(d)?;
                Self::parse(&raw).ok_or_else(|| {
                    serde::de::Error::custom(format!("unknown {}: {raw}", stringify!($name)))
                })
            }
        }
    };
}

string_enum!(IssueStatus {
    Backlog => "backlog",
    Todo => "todo",
    InProgress => "in_progress",
    InReview => "in_review",
    Blocked => "blocked",
    Done => "done",
    Cancelled => "cancelled",
});

impl IssueStatus {
    /// States where an agent run may be live or queued behind the issue.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            IssueStatus::Todo | IssueStatus::InProgress | IssueStatus::InReview
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, IssueStatus::Done | IssueStatus::Cancelled)
    }

    /// How the status is written for people.
    pub fn title(self) -> &'static str {
        match self {
            IssueStatus::Backlog => "Backlog",
            IssueStatus::Todo => "To do",
            IssueStatus::InProgress => "In progress",
            IssueStatus::InReview => "In review",
            IssueStatus::Blocked => "Blocked",
            IssueStatus::Done => "Done",
            IssueStatus::Cancelled => "Cancelled",
        }
    }

    /// The six columns a board shows, in the order work moves through them.
    pub fn board() -> [IssueStatus; 6] {
        [
            IssueStatus::Backlog,
            IssueStatus::Todo,
            IssueStatus::InProgress,
            IssueStatus::Blocked,
            IssueStatus::InReview,
            IssueStatus::Done,
        ]
    }
}

string_enum!(RunStatus {
    Queued => "queued",
    Running => "running",
    Succeeded => "succeeded",
    Failed => "failed",
    Cancelled => "cancelled",
    TimedOut => "timed_out",
});

impl RunStatus {
    pub fn is_live(self) -> bool {
        matches!(self, RunStatus::Queued | RunStatus::Running)
    }
}

/// The longest commit subject a turn may give: what fits a `git log --oneline`
/// line and GitHub's commit list without being cut.
pub const COMMIT_SUBJECT_MAX: usize = 72;

/// The commit subject an agent gave its turn with `HULAHOOP_COMMIT: <subject>`.
///
/// The last such line wins, as with the verdict. Anything past
/// [`COMMIT_SUBJECT_MAX`] characters is cut at the last whole word, so a long
/// subject stays readable instead of ending mid-word.
pub fn commit_subject(text: &str) -> Option<String> {
    const MARKER: &str = "hulahoop_commit:";
    let index = text.to_lowercase().rfind(MARKER)?;
    clean_commit_subject(text[index + MARKER.len()..].lines().next()?)
}

/// A commit subject as an agent gave it, cleaned: wrapping backticks, quotes
/// and asterisks dropped, and anything past [`COMMIT_SUBJECT_MAX`] characters
/// cut at the last whole word. `None` when nothing is left.
pub fn clean_commit_subject(raw: &str) -> Option<String> {
    // Agents write markdown; a subject wrapped in backticks or quotes is still
    // the subject.
    let subject = raw
        .trim()
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '*'))
        .trim();
    if subject.is_empty() {
        return None;
    }
    if subject.chars().count() <= COMMIT_SUBJECT_MAX {
        return Some(subject.to_string());
    }
    let cut: String = subject.chars().take(COMMIT_SUBJECT_MAX).collect();
    let words = match cut.rfind(' ') {
        Some(space) if space > COMMIT_SUBJECT_MAX / 2 => &cut[..space],
        _ => &cut[..],
    };
    Some(
        words
            .trim_end_matches([',', ';', ':', '-', ' '])
            .to_string(),
    )
}

/// The author name a run's commits carry: the app's slug and the agent's own
/// name, so `jj log` answers "who wrote this" without a role anywhere. The team
/// a task passes through is named in the workflow, and those names are the ones
/// the commits should carry.
pub fn commit_name(app_slug: Option<&str>, agent: Option<&str>) -> String {
    let app = app_slug.map(str::trim).filter(|value| !value.is_empty());
    match (app, agent.map(slugify).filter(|value| !value.is_empty())) {
        (Some(app), Some(agent)) => format!("{app}-{agent}"),
        (Some(app), None) => app.to_string(),
        (None, Some(agent)) => agent,
        (None, None) => "hulahoop".to_string(),
    }
}

/// The address GitHub rewrites into a link to the app's bot user.
///
/// The form is `<app id>+<slug>[-<agent>][bot]@users.noreply.github.com`; with
/// any other address the commit shows up unattributed, which reads as if a human
/// wrote it. Without an app and an agent there is nothing honest to build, so a
/// non-routable address stands in.
pub fn commit_email(app_id: Option<&str>, app_slug: Option<&str>, agent: Option<&str>) -> String {
    let id = app_id.map(str::trim).filter(|value| !value.is_empty());
    let app = app_slug.map(str::trim).filter(|value| !value.is_empty());
    let agent = agent.map(slugify).filter(|value| !value.is_empty());
    match (id, app, agent) {
        (Some(id), Some(app), Some(agent)) => {
            format!("{id}+{app}-{agent}[bot]@users.noreply.github.com")
        }
        (Some(id), Some(app), None) => format!("{id}+{app}[bot]@users.noreply.github.com"),
        _ => "hulahoop@hulahoop.invalid".to_string(),
    }
}

/// A display name reduced to something a git identity can hold: lowercase
/// ASCII words joined by single dashes. Anything a name cannot carry is dropped,
/// so `Ada Lovelace (plans)` still yields `ada-lovelace-plans`.
pub fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut gap = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.extend(ch.to_lowercase());
        } else {
            gap = true;
        }
    }
    out.trim_matches('-').to_string()
}

string_enum!(Adapter {
    Pi => "pi",
    ClaudeCode => "claude_code",
    Fake => "fake",
});

string_enum!(RunFlag {
    TouchedContract => "touched_contract",
    LargeDiff => "large_diff",
    ArtifactLimit => "artifact_limit",
});

string_enum!(AuthorType {
    Human => "human",
    Agent => "agent",
    Server => "server",
});

string_enum!(Vcs {
    Jj => "jj",
    Git => "git",
});

string_enum!(CheckoutState {
    Creating => "creating",
    Ready => "ready",
    Cleaning => "cleaning",
    Removed => "removed",
});

string_enum!(OwnerKind {
    Run => "run",
    Preflight => "preflight",
});

/// Everything that can move an issue, as a value. Keeping events as data lets
/// the table below stay the single place a transition is decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum IssueEvent {
    /** Backlog is yours; To do is where the team picks work up. */
    Plan,
    Unplan,
    /** An agent takes the task, or starts another attempt at it. */
    Start,
    /** The agent finished and handed the work over for review. */
    Submit,
    RequestChanges,
    /** The pull request merged, which is what closes a task. */
    Merge,
    Blocked,
    Resume,
    Reopen,
    CancelRun,
    Abandon,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TransitionError {
    #[error("a task in `{from}` cannot handle `{event}`")]
    NotAllowed { from: IssueStatus, event: String },
    #[error("`{from}` is terminal, so it has to be reopened first")]
    Terminal { from: IssueStatus },
}

/// The task state machine: six statuses, six moves.
///
/// Backlog and To do are the human's line. To do is the queue an agent reads, so
/// moving a task there is what asks for work; from To do the agent ever only goes
/// forward, to review, and the merge closes it.
pub fn next(from: IssueStatus, event: &IssueEvent) -> Result<IssueStatus, TransitionError> {
    use IssueEvent as E;
    use IssueStatus as S;

    let to = match (from, event) {
        (S::Backlog, E::Plan) => S::Todo,
        (S::Todo, E::Unplan) => S::Backlog,
        (S::Todo, E::Start) => S::InProgress,
        (S::InProgress, E::Start) => S::InProgress,
        (S::InProgress, E::Submit) => S::InReview,
        (S::InReview, E::RequestChanges) => S::InProgress,
        (S::InReview, E::Merge) => S::Done,
        (S::Blocked, E::Resume) => S::InProgress,
        (_, E::Reopen) if from.is_terminal() => S::Todo,
        (_, E::Blocked) if from.is_active() || from == S::Backlog => S::Blocked,
        (_, E::Abandon) if !from.is_terminal() => S::Cancelled,
        (_, E::CancelRun) if from.is_active() => from,
        (_, _) if from.is_terminal() => return Err(TransitionError::Terminal { from }),
        (from, event) => {
            return Err(TransitionError::NotAllowed {
                from,
                event: format!("{event:?}"),
            })
        }
    };

    Ok(to)
}

/// `resumeIssue` returns to the status the task left, so the caller has to say
/// what that was. The server passes `issues.status_before_blocked`.
pub fn resume_to(status_before_blocked: Option<IssueStatus>) -> Option<IssueStatus> {
    status_before_blocked.filter(|s| s.is_active() || *s == IssueStatus::Backlog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use IssueEvent as E;
    use IssueStatus as S;

    #[test]
    fn a_turn_names_its_commit() {
        let text = "Done.\n\nHULAHOOP_COMMIT: `Add project colours and the settings dialog`\nHULAHOOP_VERDICT: done";
        assert_eq!(
            commit_subject(text).as_deref(),
            Some("Add project colours and the settings dialog")
        );
        assert_eq!(commit_subject("HULAHOOP_VERDICT: done"), None);
        assert_eq!(
            commit_subject("hulahoop_commit:   \nHULAHOOP_VERDICT: done"),
            None
        );
        // The last one wins.
        assert_eq!(
            commit_subject("HULAHOOP_COMMIT: first\nHULAHOOP_COMMIT: second").as_deref(),
            Some("second")
        );
        // Too long: cut at a whole word, within the limit.
        let long = format!(
            "HULAHOOP_COMMIT: {}",
            "Refuse to unlink a repository that has run history ".repeat(3)
        );
        let subject = commit_subject(&long).unwrap();
        assert!(subject.chars().count() <= COMMIT_SUBJECT_MAX);
        let rest = long.split_once(subject.as_str()).unwrap().1;
        assert!(rest.starts_with(' '), "cut mid-word: {subject}");
    }

    /// `name_commit` stores a title cleaned as a marker's subject is.
    #[test]
    fn a_named_commit_title_is_cleaned_as_a_marker_subject_is() {
        assert_eq!(
            clean_commit_subject("  `Add project colours and the settings dialog` ").as_deref(),
            Some("Add project colours and the settings dialog")
        );
        assert_eq!(
            clean_commit_subject("**\"Quoted\"**").as_deref(),
            Some("Quoted")
        );
        assert_eq!(clean_commit_subject("   "), None);
        assert_eq!(clean_commit_subject(" `` "), None);
        let long = "Refuse to unlink a repository that has run history ".repeat(3);
        let subject = clean_commit_subject(&long).unwrap();
        assert!(subject.chars().count() <= COMMIT_SUBJECT_MAX);
        assert_eq!(
            Some(subject),
            commit_subject(&format!("HULAHOOP_COMMIT: {long}")),
            "the marker and the tool cut alike"
        );
    }

    #[test]
    fn a_patch_is_capped_at_a_file_boundary() {
        let one = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n";
        let two = "diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-c\n+d\n";
        let patch = format!("{one}{two}");
        assert_eq!(cap_patch(&patch, patch.len()), patch);
        // Anything short of both files is the first file, whole.
        assert_eq!(cap_patch(&patch, patch.len() - 1), one);
        assert_eq!(cap_patch(&patch, one.len()), one);
        // A first file too big on its own is cut at a line.
        assert_eq!(cap_patch(one, 20), "diff --git a/a b/a\n");
        assert_eq!(cap_patch(one, 3), "");
        // Never inside a character.
        assert_eq!(cap_patch("é\né\n", 4), "é\n");
    }

    #[test]
    fn the_team_only_works_forward() {
        assert_eq!(next(S::Todo, &E::Start).unwrap(), S::InProgress);
        assert_eq!(next(S::InProgress, &E::Submit).unwrap(), S::InReview);
        assert_eq!(next(S::InReview, &E::Merge).unwrap(), S::Done);
        // No shortcut from the queue straight to review.
        assert!(next(S::Todo, &E::Submit).is_err());
        assert!(next(S::Backlog, &E::Start).is_err());
    }

    #[test]
    fn backlog_is_the_human_line() {
        assert_eq!(next(S::Backlog, &E::Plan).unwrap(), S::Todo);
        assert_eq!(next(S::Todo, &E::Unplan).unwrap(), S::Backlog);
    }

    #[test]
    fn review_can_send_work_back() {
        assert_eq!(
            next(S::InReview, &E::RequestChanges).unwrap(),
            S::InProgress
        );
    }

    #[test]
    fn blocked_and_resumed_from_every_working_state() {
        for status in [S::Todo, S::InProgress, S::InReview] {
            assert_eq!(next(status, &E::Blocked).unwrap(), S::Blocked);
            assert_eq!(resume_to(Some(status)), Some(status));
        }
        assert_eq!(next(S::Blocked, &E::Resume).unwrap(), S::InProgress);
    }

    #[test]
    fn terminal_states_need_reopening() {
        for status in [S::Done, S::Cancelled] {
            assert_eq!(
                next(status, &E::Abandon),
                Err(TransitionError::Terminal { from: status })
            );
            assert_eq!(next(status, &E::Reopen).unwrap(), S::Todo);
        }
    }

    #[test]
    fn abandoning_ends_a_live_task() {
        assert_eq!(next(S::InProgress, &E::Abandon).unwrap(), S::Cancelled);
        assert_eq!(next(S::InProgress, &E::CancelRun).unwrap(), S::InProgress);
    }

    #[test]
    fn the_board_shows_six_columns() {
        assert_eq!(IssueStatus::board().len(), 6);
        assert!(IssueStatus::board().contains(&S::Blocked));
        assert!(!IssueStatus::board().contains(&S::Cancelled));
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn a_name_becomes_a_slug_a_git_identity_can_hold() {
        assert_eq!(slugify("Architect"), "architect");
        assert_eq!(slugify("Test Author"), "test-author");
        assert_eq!(slugify("Ada Lovelace (plans)"), "ada-lovelace-plans");
        assert_eq!(slugify("  Review   Bot  "), "review-bot");
    }

    #[test]
    fn the_commit_is_named_after_the_agent_not_a_role() {
        assert_eq!(
            commit_name(Some("hulahoop-dev"), Some("Test Author")),
            "hulahoop-dev-test-author"
        );
        assert_eq!(
            commit_email(Some("5834164"), Some("hulahoop-dev"), Some("Architect")),
            "5834164+hulahoop-dev-architect[bot]@users.noreply.github.com"
        );
    }

    #[test]
    fn without_an_agent_name_the_app_stands_alone() {
        assert_eq!(commit_name(Some("hulahoop-dev"), None), "hulahoop-dev");
        assert_eq!(commit_name(None, Some("Architect")), "architect");
        assert_eq!(commit_name(None, None), "hulahoop");
        assert_eq!(
            commit_email(None, None, Some("Architect")),
            "hulahoop@hulahoop.invalid"
        );
        assert_eq!(
            commit_email(Some("5834164"), Some("hulahoop-dev"), None),
            "5834164+hulahoop-dev[bot]@users.noreply.github.com"
        );
    }
}

#[cfg(test)]
mod completion_limit_tests {
    use super::*;

    #[test]
    fn the_body_limit_leaves_room_over_the_trimmed_worst_case() {
        let paths = COMPLETION_PATHS_LIMIT * 1024;
        let worst =
            COMPLETION_DIFF_LIMIT + COMPLETION_PLAN_LIMIT + 4 * COMPLETION_TEXT_LIMIT + paths;
        assert!(COMPLETION_BODY_LIMIT >= 2 * worst, "JSON escaping fits");
        const { assert!(COMPLETION_BODY_LIMIT > 2 * 1024 * 1024) };
    }

    #[test]
    fn text_within_the_limit_is_untouched() {
        assert_eq!(trim_text("abc", 3), "abc");
        assert_eq!(trim_tail("abc", 3), "abc");
        assert_eq!(trim_text("", 3), "");
    }

    #[test]
    fn head_trim_keeps_the_start_and_says_what_was_dropped() {
        let text = "a".repeat(100) + "END";
        let out = trim_text(&text, 50);
        assert!(out.starts_with(&"a".repeat(50)));
        assert!(!out.contains("END"));
        assert!(out.contains("dropped"), "{out}");
        assert_eq!(out.len(), 50 + "\n\n[… 53 bytes dropped]".len());
    }

    #[test]
    fn tail_trim_keeps_the_end_and_says_what_was_dropped() {
        let text = "START".to_string() + &"a".repeat(100);
        let out = trim_tail(&text, 50);
        assert!(out.ends_with(&"a".repeat(50)));
        assert!(!out.contains("START"));
        assert!(out.contains("dropped"), "{out}");
    }

    #[test]
    fn a_cut_never_splits_a_multibyte_character() {
        let text = "é".repeat(100);
        for limit in [1, 2, 3, 51] {
            let _ = trim_text(&text, limit);
            let _ = trim_tail(&text, limit);
        }
        let out = trim_text(&text, 51);
        assert!(out.starts_with(&"é".repeat(25)));
    }
}
