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
mod tests {
    use super::*;
    use std::{env, fs};

    fn spec(body: &str) -> RunSpec {
        RunSpec {
            run_id: Uuid::nil(),
            issue_id: Uuid::nil(),
            attempt: 1,
            issue: IssueInput {
                title: "Add multiplication".into(),
                body: body.into(),
                priority: "high".into(),
            },
            repo: Some(RepoInput {
                name: "fixture".into(),
                base_bookmark: "main".into(),
            }),
            checkout: CheckoutInput {
                path: "/tmp/checkout".into(),
                base_bookmark: "main".into(),
            },
            parent: None,
            previous_review: None,
            blocked_answer: None,
            returned: None,
            limits: Limits::default(),
            skills: vec![],
            memories: vec![],
            files: vec![FileInput {
                id: Uuid::nil(),
                title: "Spec".into(),
                filename: "spec.md".into(),
                path: "/tmp/artifacts/spec.md".into(),
            }],
            project_files: vec![],
            comments: vec![CommentInput {
                author: "you".into(),
                body: "Please keep the API stable.".into(),
                created_at: "2026-01-01T00:00:00Z".into(),
            }],
            plan: None,
            pull_request: None,
            project_repos: vec![],
            part_of: None,
            sub_tasks: vec![],
            started_by: None,
        }
    }

    fn plan(content: String) -> PlanInput {
        PlanInput {
            id: Uuid::nil(),
            title: "Plan".into(),
            author: "Architect".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            content,
        }
    }

    #[test]
    fn round_trips_through_a_file() {
        let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("input.json");
        let original = spec("body");
        original.write(&path).unwrap();
        assert_eq!(RunSpec::read(&path).unwrap(), original);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_repo_less_spec_round_trips_with_no_repository() {
        let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("input.json");
        let mut original = spec("body");
        original.repo = None;
        original.write(&path).unwrap();
        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(raw["repo"].is_null());
        assert_eq!(RunSpec::read(&path).unwrap(), original);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn oversized_bodies_are_truncated_and_marked() {
        let big = "x".repeat(MAX_TEXT_BYTES * 2);
        let trimmed = spec(&big).truncate_text();
        assert!(trimmed.issue.body.len() <= MAX_TEXT_BYTES + 64);
        assert!(trimmed.issue.body.contains("truncated at"));
    }

    #[test]
    fn long_comments_are_cut_shorter_than_bodies() {
        let mut long = spec("body");
        long.comments[0].body = "y".repeat(MAX_COMMENT_BYTES * 3);
        let trimmed = long.truncate_text();
        assert!(trimmed.comments[0].body.len() <= MAX_COMMENT_BYTES + 64);
        assert!(trimmed.comments[0].body.contains("truncated at"));
    }

    #[test]
    fn a_previous_review_round_trips_and_is_truncated() {
        let mut original = spec("body");
        original.previous_review = Some(PreviousReview {
            verdict: "changes_requested".into(),
            body: "z".repeat(MAX_TEXT_BYTES * 2),
            handover: "h".repeat(MAX_TEXT_BYTES * 2),
        });
        let trimmed = original.truncate_text();
        let previous = trimmed.previous_review.unwrap();
        assert_eq!(previous.verdict, "changes_requested");
        assert!(previous.body.len() <= MAX_TEXT_BYTES + 64);
        assert!(previous.body.contains("truncated at"));
        assert!(previous.handover.len() <= MAX_TEXT_BYTES + 64);
        assert!(previous.handover.contains("truncated at"));
    }

    #[test]
    fn an_old_input_without_a_previous_review_still_reads() {
        let mut value = serde_json::to_value(spec("body")).unwrap();
        value.as_object_mut().unwrap().remove("previous_review");
        let read: RunSpec = serde_json::from_value(value).unwrap();
        assert!(read.previous_review.is_none());
    }

    #[test]
    fn a_plan_round_trips_through_a_file() {
        let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("input.json");
        let mut original = spec("body");
        original.plan = Some(plan("# Plan\n\nUse Argon2id.".into()));
        original.write(&path).unwrap();
        let read = RunSpec::read(&path).unwrap();
        assert_eq!(read, original);
        assert_eq!(read.plan.unwrap().author, "Architect");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_input_without_a_plan_still_reads() {
        let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("input.json");
        spec("body").write(&path).unwrap();
        let mut raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        raw.as_object_mut().unwrap().remove("plan");
        fs::write(&path, raw.to_string()).unwrap();
        assert_eq!(RunSpec::read(&path).unwrap().plan, None);
        fs::remove_dir_all(&dir).ok();
    }

    /// The plan is the contract for later turns: it is never cut, however long.
    #[test]
    fn a_long_plan_is_left_uncut() {
        let mut long = spec("body");
        let content = "p".repeat(20_000);
        long.plan = Some(plan(content.clone()));
        let trimmed = long.truncate_text();
        assert_eq!(trimmed.plan.unwrap().content, content);

        let mut huge = spec("body");
        let content = "q".repeat(MAX_TEXT_BYTES * 3);
        huge.plan = Some(plan(content.clone()));
        assert_eq!(huge.truncate_text().plan.unwrap().content, content);
    }

    fn feedback() -> PullRequestInput {
        PullRequestInput {
            number: 7,
            url: "https://github.com/acme/widgets/pull/7".into(),
            head_sha: "abc123".into(),
            checks: vec![FailingCheck {
                name: "ci".into(),
                conclusion: "failure".into(),
                url: Some("https://github.com/acme/widgets/runs/1".into()),
                title: Some("1 test failed".into()),
                summary: Some("s".repeat(MAX_COMMENT_BYTES * 3)),
                annotations: vec![CheckAnnotation {
                    path: "src/lib.rs".into(),
                    start_line: 4,
                    level: "failure".into(),
                    title: Some("rust/unused".into()),
                    message: "m".repeat(MAX_COMMENT_BYTES * 3),
                }],
            }],
            comments: vec![ReviewCommentInput {
                path: "src/lib.rs".into(),
                line: 4,
                author: "github-advanced-security[bot]".into(),
                body: "b".repeat(MAX_COMMENT_BYTES * 3),
                url: None,
            }],
            omitted_checks: 0,
            omitted_comments: 0,
        }
    }

    #[test]
    fn pull_request_feedback_round_trips_and_is_cut_to_the_comment_limit() {
        let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("input.json");
        let mut original = spec("body");
        original.pull_request = Some(feedback());
        original.write(&path).unwrap();
        assert_eq!(RunSpec::read(&path).unwrap(), original);

        let trimmed = original.truncate_text().pull_request.unwrap();
        let check = &trimmed.checks[0];
        assert!(check.summary.as_ref().unwrap().len() <= MAX_COMMENT_BYTES + 64);
        assert!(check.summary.as_ref().unwrap().contains("truncated at"));
        assert!(check.annotations[0].message.len() <= MAX_COMMENT_BYTES + 64);
        assert!(trimmed.comments[0].body.len() <= MAX_COMMENT_BYTES + 64);
        assert!(trimmed.comments[0].body.contains("truncated at"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn too_many_checks_annotations_and_comments_are_capped_and_counted() {
        let mut big = feedback();
        let check = big.checks[0].clone();
        big.checks = vec![check; MAX_PR_CHECKS + 5];
        for check in &mut big.checks {
            check.annotations = vec![check.annotations[0].clone(); MAX_PR_ANNOTATIONS + 5];
        }
        let comment = big.comments[0].clone();
        big.comments = vec![comment; MAX_PR_COMMENTS + 3];
        let mut original = spec("body");
        original.pull_request = Some(big);
        let trimmed = original.truncate_text().pull_request.unwrap();
        assert_eq!(trimmed.checks.len(), MAX_PR_CHECKS);
        assert_eq!(trimmed.omitted_checks, 5);
        assert!(trimmed
            .checks
            .iter()
            .all(|c| c.annotations.len() == MAX_PR_ANNOTATIONS));
        assert_eq!(trimmed.comments.len(), MAX_PR_COMMENTS);
        assert_eq!(trimmed.omitted_comments, 3);
    }

    #[test]
    fn no_pull_request_is_no_section_and_an_old_input_still_reads() {
        let mut value = serde_json::to_value(spec("body")).unwrap();
        assert!(value
            .get("pull_request")
            .is_none_or(serde_json::Value::is_null));
        value.as_object_mut().unwrap().remove("pull_request");
        let read: RunSpec = serde_json::from_value(value).unwrap();
        assert!(read.pull_request.is_none());
    }

    fn project_repos() -> Vec<ProjectRepoInput> {
        vec![
            ProjectRepoInput {
                name: "api".into(),
                description: "The billing API.".into(),
                path: "/data/reference/01".into(),
                base_bookmark: "main".into(),
                own: true,
                full_name: None,
                empty: false,
            },
            ProjectRepoInput {
                name: "web".into(),
                description: "".into(),
                path: "/data/reference/02".into(),
                base_bookmark: "trunk".into(),
                own: false,
                full_name: Some("acme/web".into()),
                empty: true,
            },
        ]
    }

    #[test]
    fn project_repos_round_trip_through_a_file() {
        let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("input.json");
        let mut original = spec("body");
        original.project_repos = project_repos();
        original.write(&path).unwrap();
        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let listed = raw["project_repos"].as_array().unwrap();
        assert_eq!(listed.len(), 2);
        for key in ["name", "description", "path", "base_bookmark", "own"] {
            assert!(
                listed[0].get(key).is_some(),
                "project_repos entry has no {key}"
            );
        }
        assert_eq!(listed[0]["description"], "The billing API.");
        assert_eq!(listed[0]["own"], true);
        assert_eq!(listed[1]["own"], false);
        assert_eq!(RunSpec::read(&path).unwrap(), original);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_input_without_project_repos_still_reads() {
        let mut value = serde_json::to_value(spec("body")).unwrap();
        value.as_object_mut().unwrap().remove("project_repos");
        let read: RunSpec = serde_json::from_value(value).unwrap();
        assert!(read.project_repos.is_empty());
    }
}
