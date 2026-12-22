//! `input.json`: the only channel task data arrives through.
//!
//! The server writes one file per run and passes its path in `HULAHOOP_INPUT`.
//! Nothing about the issue travels in argv or in the environment, because both
//! leak into `ps` and into the agent's own tool output.

use crate::DIFF_LINE_LIMIT;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Inputs are bounded: an issue body is not a place to paste a repository.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

/// A comment is a note, not a document. Anything longer is cut so twenty of
/// them still fit comfortably in a prompt.
pub const MAX_COMMENT_BYTES: usize = 4 * 1024;

/// How many recent comments a run is handed. The oldest drop off first; the
/// agent can always ask for the full thread through the task.
pub const MAX_RUN_COMMENTS: usize = 20;

/// How many failing checks, annotations per check and review comments the
/// `pull_request` section carries. The rest is counted, not sent.
pub const MAX_PR_CHECKS: usize = 20;
pub const MAX_PR_ANNOTATIONS: usize = 30;
pub const MAX_PR_COMMENTS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RunSpec {
    pub run_id: Uuid,
    pub issue_id: Uuid,
    pub attempt: i64,
    pub issue: IssueInput,
    /// `None` for a task with no repository: the run works in an empty scratch
    /// directory (`checkout.path`), with nothing to commit and no pull request.
    #[serde(default)]
    pub repo: Option<RepoInput>,
    pub checkout: CheckoutInput,
    pub parent: Option<ParentInput>,
    /// Set when this agent has reviewed the task before: its newest review and
    /// the handover that answers it, so a later review checks what it asked for.
    #[serde(default)]
    pub previous_review: Option<PreviousReview>,
    pub blocked_answer: Option<BlockedAnswer>,
    /// Set when the turn before this one returned the task to this agent
    /// through `return_task`: who returned it and why its work must change.
    #[serde(default)]
    pub returned: Option<ReturnedInput>,
    pub limits: Limits,
    /// The skills this agent carries, so the runner can write them into the
    /// checkout where the harness looks for them.
    #[serde(default)]
    pub skills: Vec<SkillInput>,
    /// The memory notes listed in the prompt's index, so the runner can write
    /// them into `.hulahoop/memory/` for the agent to open. The run's
    /// repository's onboarding note, when it has one, is the first, as
    /// `onboarding.md`, whatever the index budget.
    #[serde(default)]
    pub memories: Vec<MemoryNote>,
    /// Files attached to the task, as absolute paths the agent can read.
    #[serde(default)]
    pub files: Vec<FileInput>,
    /// The artifacts of the task's project: reference material (a prototype,
    /// a spec, notes) a task may point at without attaching it. Same shape as
    /// `files`; a document's text is written to a file for the run.
    #[serde(default)]
    pub project_files: Vec<FileInput>,
    /// What people (and Lumi) said on the task since the previous run started,
    /// oldest first, so a nudge or a clarification reaches the next turn.
    #[serde(default)]
    pub comments: Vec<CommentInput>,
    /// The task's current plan, whole. It is the contract the turn builds
    /// against, so `truncate_text` never cuts it.
    #[serde(default)]
    pub plan: Option<PlanInput>,
    /// What GitHub says is wrong with the task's pull request: checks that are
    /// not passing and unresolved review comments. Absent when there is no pull
    /// request, GitHub could not be read, or nothing is wrong.
    #[serde(default)]
    pub pull_request: Option<PullRequestInput>,
    /// Every repository of the task's project, each as a read-only reference
    /// copy at its base. Empty when the project has fewer than two.
    #[serde(default)]
    pub project_repos: Vec<ProjectRepoInput>,
    /// Set when the task is a sub-task: the parent's goal and plan, which
    /// the task's own description does not repeat. Never cut by
    /// `truncate_text`, for the same reason as `plan`.
    #[serde(default)]
    pub part_of: Option<PartOfInput>,
    /// Set when the task is a parent: its sub-tasks in order, so a planning
    /// turn a person asked for again plans only what has not started. Never
    /// cut by `truncate_text`.
    #[serde(default)]
    pub sub_tasks: Vec<SubTaskInput>,
    /// The person's comment that started this turn, when one did: the turn
    /// opens with a reply to it.
    #[serde(default)]
    pub started_by: Option<CommentInput>,
}

/// The parent of a sub-task, as its run reads it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PartOfInput {
    pub key: String,
    pub title: String,
    /// The parent's description: the goal of the whole.
    pub body: String,
    /// The parent's plan, whole; `None` when it has none.
    pub plan: Option<String>,
}

/// One sub-task of a parent, as the parent's run reads it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubTaskInput {
    pub key: String,
    pub title: String,
    pub status: String,
    /// Its repository's name; `None` when it has none.
    pub repository: Option<String>,
    /// Whether any run ever started on it; a split leaves a started one alone.
    pub started: bool,
}

/// One repository of the run's project, shown as a reference copy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRepoInput {
    pub name: String,
    /// One line; "" when there is none.
    pub description: String,
    /// The reference copy: the repository at its base, for reading.
    pub path: PathBuf,
    pub base_bookmark: String,
    /// Whether this is the repository the run's checkout belongs to.
    pub own: bool,
    /// `owner/name` when the repository is on GitHub.
    #[serde(default)]
    pub full_name: Option<String>,
    /// Whether its base had no files at the last fetch.
    #[serde(default)]
    pub empty: bool,
}

/// The state of a pull request a rework has to fix.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequestInput {
    pub number: i64,
    pub url: String,
    pub head_sha: String,
    pub checks: Vec<FailingCheck>,
    pub comments: Vec<ReviewCommentInput>,
    /// Failing checks left out because of `MAX_PR_CHECKS`.
    #[serde(default)]
    pub omitted_checks: u32,
    /// Unresolved comments left out because of `MAX_PR_COMMENTS`.
    #[serde(default)]
    pub omitted_comments: u32,
}

/// A check run or commit status that is not passing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FailingCheck {
    pub name: String,
    pub conclusion: String,
    pub url: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    #[serde(default)]
    pub annotations: Vec<CheckAnnotation>,
}

/// One line-level finding a check reported, such as a code scanning alert.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckAnnotation {
    pub path: String,
    pub start_line: i64,
    pub level: String,
    pub title: Option<String>,
    pub message: String,
}

/// An unresolved review comment, from a person or a bot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReviewCommentInput {
    pub path: String,
    pub line: i64,
    pub author: String,
    pub body: String,
    pub url: Option<String>,
}

/// The task's plan artifact as it stands now, including a person's edits.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanInput {
    pub id: Uuid,
    pub title: String,
    pub author: String,
    pub updated_at: String,
    pub content: String,
}

/// One file attached to the task, or held by one of its project's artifacts.
/// `path` points into the server's artifact store or the run's own directory,
/// and the runner shows exactly these paths to a sandboxed agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileInput {
    pub id: Uuid,
    pub title: String,
    pub filename: String,
    pub path: PathBuf,
}

/// One comment on the task, already reduced to who said it and what they said.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommentInput {
    pub author: String,
    pub body: String,
    pub created_at: String,
}

/// One skill, ready to be written as `SKILL.md`. The body is the whole file as
/// the workspace keeps it; the runner adds nothing to it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillInput {
    pub name: String,
    pub description: String,
    pub body: String,
}

/// One memory note, ready to be written as `.hulahoop/memory/<file>`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryNote {
    pub file: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssueInput {
    pub title: String,
    pub body: String,
    pub priority: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoInput {
    pub name: String,
    pub base_bookmark: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckoutInput {
    pub path: PathBuf,
    pub base_bookmark: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParentInput {
    pub head_bookmark: String,
    pub verdict: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreviousReview {
    pub verdict: String,
    pub body: String,
    /// What the other agent said when it answered the review; empty when no one has.
    pub handover: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockedAnswer {
    pub question: String,
    pub answer: String,
    /// How the pair concerns the agent reading it: for the one that asked, that
    /// the work done before the question stands, so the turn acts on the answer
    /// and does not start over; for an agent the answer names, that it goes
    /// first and the asker follows. Empty for any other agent.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// A return to the agent reading it: an agent after it in the status could
/// not go on until its output changes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReturnedInput {
    /// The name of the agent that returned the task.
    pub by: String,
    /// Why that agent could not go on.
    pub reason: String,
}

/// What an agent is told when it gets the answer to its own question.
pub const OWN_QUESTION_NOTE: &str = "You asked this question at the end of your previous turn on this task, and a person has answered it. Continue from where you stopped: act on the answer and finish the turn. The work and checks you did before asking still stand, so do not repeat them unless the answer changes what they covered.";

/// What an agent is told when a person's answer to `asker`'s question names
/// it to take the next turn: the work is its own, and the asker follows.
pub fn named_in_answer_note(asker: &str) -> String {
    format!("A person answered this question, which {asker} asked, and named you to take the next turn. Do what the answer asks of you; {asker} takes its turn after yours.")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Limits {
    pub wall_clock_minutes: i64,
    pub diff_line_limit: i64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            wall_clock_minutes: crate::AGENT_WALL_CLOCK_MINUTES,
            diff_line_limit: DIFF_LINE_LIMIT,
        }
    }
}

impl RunSpec {
    /// Trim every free-text field to the cap, so a 200 KB body cannot become a
    /// 200 KB prompt. Truncation is recorded in the text itself: an agent that
    /// sees an ellipsis knows the input was cut.
    pub fn truncate_text(mut self) -> Self {
        self.issue.title = truncate(&self.issue.title);
        self.issue.body = truncate(&self.issue.body);
        for comment in &mut self.comments {
            comment.body = truncate_to(&comment.body, MAX_COMMENT_BYTES);
        }
        if let Some(pull_request) = &mut self.pull_request {
            pull_request.cap();
        }
        if let Some(parent) = &mut self.parent {
            parent.body = truncate(&parent.body);
        }
        if let Some(previous) = &mut self.previous_review {
            previous.body = truncate(&previous.body);
            previous.handover = truncate(&previous.handover);
        }
        if let Some(answer) = &mut self.blocked_answer {
            answer.question = truncate(&answer.question);
            answer.answer = truncate(&answer.answer);
        }
        if let Some(returned) = &mut self.returned {
            returned.reason = truncate(&returned.reason);
        }
        if let Some(comment) = &mut self.started_by {
            comment.body = truncate_to(&comment.body, MAX_COMMENT_BYTES);
        }
        self
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self)?;
        fs::write(path, json)
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        serde_json::from_slice(&bytes).map_err(|error| Error::new(ErrorKind::InvalidData, error))
    }
}

impl PullRequestInput {
    /// Bound the section like the rest of the input: keep the first checks and
    /// the newest comments, cut every text, and count what was dropped.
    fn cap(&mut self) {
        if self.checks.len() > MAX_PR_CHECKS {
            self.omitted_checks += (self.checks.len() - MAX_PR_CHECKS) as u32;
            self.checks.truncate(MAX_PR_CHECKS);
        }
        for check in &mut self.checks {
            check.annotations.truncate(MAX_PR_ANNOTATIONS);
            for text in [&mut check.title, &mut check.summary].into_iter().flatten() {
                *text = truncate_to(text, MAX_COMMENT_BYTES);
            }
            for note in &mut check.annotations {
                note.message = truncate_to(&note.message, MAX_COMMENT_BYTES);
            }
        }
        if self.comments.len() > MAX_PR_COMMENTS {
            let dropped = self.comments.len() - MAX_PR_COMMENTS;
            self.omitted_comments += dropped as u32;
            self.comments.drain(..dropped);
        }
        for comment in &mut self.comments {
            comment.body = truncate_to(&comment.body, MAX_COMMENT_BYTES);
        }
    }
}

fn truncate(text: &str) -> String {
    truncate_to(text, MAX_TEXT_BYTES)
}

fn truncate_to(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n[truncated at {limit} bytes]", &text[..end])
}

#[cfg(test)]
mod tests;
