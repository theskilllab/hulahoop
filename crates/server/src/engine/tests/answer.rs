//! An answer to an agent's question resumes the status where it stopped: the
//! agent that asked takes the next turn, agents that had already served stay
//! served, and the count of turns carries on.

use super::Engine;
use crate::db::Db;
use crate::services::{CommentService, IssueService};
use chrono::{DateTime, Duration, Utc};
use hulahoop_core::{AuthorType, IssueEvent, IssueStatus};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// A task in In progress, which names the Developer then the Reviewer.
struct Task {
    directory: PathBuf,
    engine: Engine,
    issue: Uuid,
    repo: Uuid,
    developer: Uuid,
    reviewer: Uuid,
    now: DateTime<Utc>,
}

/// Which agents have served before the question, and whether a run can start
/// (an agent starts a run only once it passed its probe on the repository).
async fn in_progress(tag: &str, served: &[&str], turns_used: i64, preflight: bool) -> Task {
    let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(30);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Answer',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
        if preflight {
            sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
                    .bind(id).bind(repo).bind(now).execute(&db.pool).await.unwrap();
        }
    }
    let served: Vec<String> = served
        .iter()
        .map(|name| match *name {
            "Developer" => developer.to_string(),
            _ => reviewer.to_string(),
        })
        .collect();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'ANS-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]',?,?,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(serde_json::json!(served).to_string()).bind(turns_used)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    Task {
        directory,
        engine,
        issue,
        repo,
        developer,
        reviewer,
        now,
    }
}

impl Task {
    /// The agent's turn ends in a question: its run is over, the question is
    /// pinned with the run that asked it, and the task goes to Blocked.
    async fn ask(&self, agent: Uuid) -> Uuid {
        let run = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
                .bind(run).bind(self.issue).bind(self.repo).bind(agent).bind(self.now)
                .execute(&self.engine.db.pool).await.unwrap();
        self.engine
            .comment_on_run(
                self.issue,
                AuthorType::Agent,
                None,
                "Is a larger diff acceptable?",
                true,
                Some(run),
            )
            .await
            .unwrap();
        self.engine
            .transition(self.issue, IssueEvent::Blocked)
            .await
            .unwrap();
        run
    }

    /// The agent whose run is queued or running on the task, if any.
    async fn live_agent(&self) -> Option<Uuid> {
        sqlx::query_scalar(
            "select agent_id from runs where issue_id = ? and status in ('queued', 'running')",
        )
        .bind(self.issue)
        .fetch_optional(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// The live run ends without a verdict that moves the task.
    async fn finish_live_run(&self) {
        sqlx::query("update runs set status = 'succeeded' where issue_id = ? and status in ('queued', 'running')")
            .bind(self.issue)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn next(&self) -> Option<String> {
        let issue = IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap();
        self.engine.next_turn_agent(&issue).await.unwrap()
    }

    fn served(&self, agents: &[Uuid]) -> String {
        let ids: Vec<String> = agents.iter().map(Uuid::to_string).collect();
        serde_json::json!(ids).to_string()
    }

    fn clean_up(self) {
        let _ = fs::remove_dir_all(self.directory);
    }
}

/// The Reviewer asks after the Developer has finished: the answer goes to the
/// Reviewer alone, and the Developer is not given a turn with nothing to do.
#[tokio::test]
async fn an_answer_runs_only_the_agent_that_asked_when_the_others_had_finished() {
    let task = in_progress("answer-only-asker", &["Developer"], 2, true).await;
    task.ask(task.reviewer).await;

    let answered = task
        .engine
        .resume_issue(task.issue, "ok for now")
        .await
        .unwrap();
    assert_eq!(answered.status, "in_progress");
    assert_eq!(task.live_agent().await, Some(task.reviewer));
    assert_eq!(answered.turn_served, task.served(&[task.developer]));
    assert_eq!(answered.turn_queue, r#"["Developer","Reviewer"]"#);

    task.engine
        .mark_served(&answered, task.reviewer)
        .await
        .unwrap();
    assert_eq!(task.next().await, None, "nobody else is owed a turn");
    task.clean_up();
}

/// The Developer asks before anybody has finished: it takes the answer, and
/// the Reviewer is still owed its turn after it.
#[tokio::test]
async fn an_answer_to_the_first_agent_runs_it_and_then_the_rest() {
    let task = in_progress("answer-first", &[], 2, true).await;
    task.ask(task.developer).await;

    let answered = task
        .engine
        .resume_issue(task.issue, "ok for now")
        .await
        .unwrap();
    assert_eq!(answered.status, "in_progress");
    assert_eq!(task.live_agent().await, Some(task.developer));
    assert_eq!(answered.turns_used, 3, "the count carries on");

    task.engine
        .mark_served(&answered, task.developer)
        .await
        .unwrap();
    assert_eq!(task.next().await.as_deref(), Some("Reviewer"));
    task.clean_up();
}

/// An answer does not reset `Turns:`: the count before the question stays
/// through Blocked, and the answered turn is counted like any other.
#[tokio::test]
async fn the_turn_count_carries_on_after_an_answer() {
    let task = in_progress("answer-count", &["Developer"], 2, true).await;
    task.ask(task.reviewer).await;
    let blocked = IssueService::new(&task.engine.db)
        .get(task.issue)
        .await
        .unwrap();
    assert_eq!(blocked.status, "blocked");
    assert_eq!(blocked.turns_used, 2, "kept while blocked");

    let answered = task
        .engine
        .resume_issue(task.issue, "ok for now")
        .await
        .unwrap();
    assert_eq!(answered.turns_used, 3, "the asker's run has started");
    task.clean_up();

    // With no probe passed, the answered turn cannot start and costs nothing.
    let task = in_progress("answer-count-idle", &["Developer"], 2, false).await;
    task.ask(task.reviewer).await;
    let answered = task
        .engine
        .resume_issue(task.issue, "ok for now")
        .await
        .unwrap();
    assert_eq!(answered.status, "in_progress");
    assert_eq!(task.live_agent().await, None);
    assert_eq!(answered.turns_used, 2);
    task.clean_up();
}

/// The queue keeps the document's order through an answer, so a review that
/// asks for changes afterwards hands the work to the Developer, not back to
/// the Reviewer who has already judged it.
#[tokio::test]
async fn changes_requested_after_an_answer_starts_from_the_first_agent() {
    let task = in_progress("answer-rework", &["Developer"], 2, true).await;
    task.ask(task.reviewer).await;
    task.engine
        .resume_issue(task.issue, "ok for now")
        .await
        .unwrap();
    assert_eq!(task.live_agent().await, Some(task.reviewer));
    task.finish_live_run().await;

    task.engine.hand_back_for_rework(task.issue).await.unwrap();
    assert_eq!(task.live_agent().await, Some(task.developer));
    task.clean_up();
}

/// Only an answer resumes where the status stopped. A person who drags a
/// blocked card back starts the status from the top with a fresh count.
#[tokio::test]
async fn a_move_by_hand_out_of_blocked_starts_the_status_again() {
    let task = in_progress("answer-hand-move", &["Developer"], 2, true).await;
    task.ask(task.reviewer).await;

    let moved = task
        .engine
        .move_to(task.issue, IssueStatus::InProgress)
        .await
        .unwrap();
    assert_eq!(moved.status, "in_progress");
    assert_eq!(moved.turn_served, "[]");
    assert_eq!(
        moved.turns_used, 1,
        "a fresh count, then the Developer's run"
    );
    assert_eq!(task.live_agent().await, Some(task.developer));
    task.clean_up();
}

/// A task blocked before the turn state was kept has an empty queue: its
/// answer resumes the status as it always did, with the asker first.
#[tokio::test]
async fn a_question_blocked_before_the_state_was_kept_resumes_as_before() {
    let task = in_progress("answer-legacy", &[], 2, false).await;
    task.ask(task.reviewer).await;
    sqlx::query("update issues set turn_queue = '[]', turn_served = '[]', turns_used = 0, status_before_blocked = 'in_progress' where id = ?")
        .bind(task.issue)
        .execute(&task.engine.db.pool)
        .await
        .unwrap();

    let answered = task
        .engine
        .resume_issue(task.issue, "ok for now")
        .await
        .unwrap();
    assert_eq!(answered.status, "in_progress");
    assert_eq!(answered.turn_queue, r#"["Reviewer","Developer"]"#);
    assert_eq!(task.next().await.as_deref(), Some("Reviewer"));
    task.clean_up();
}

/// An answer must be read by somebody. When everyone had served and the
/// question names no run, the status starts again rather than idle.
#[tokio::test]
async fn an_answer_nobody_is_left_to_read_starts_the_status_again() {
    let task = in_progress("answer-nobody", &["Developer", "Reviewer"], 2, false).await;
    task.engine
        .comment_on_run(
            task.issue,
            AuthorType::Agent,
            None,
            "Is a larger diff acceptable?",
            true,
            None,
        )
        .await
        .unwrap();
    task.engine
        .transition(task.issue, IssueEvent::Blocked)
        .await
        .unwrap();

    let answered = task
        .engine
        .resume_issue(task.issue, "ok for now")
        .await
        .unwrap();
    assert_eq!(answered.status, "in_progress");
    assert_eq!(answered.turn_served, "[]");
    assert_eq!(task.next().await.as_deref(), Some("Developer"));
    task.clean_up();
}

impl Task {
    /// The task's comments oldest first, as plain JSON: the field names of the
    /// stored row.
    async fn thread(&self) -> Vec<serde_json::Value> {
        CommentService::new(&self.engine.db)
            .thread(self.issue, false)
            .await
            .unwrap()
            .into_iter()
            .map(|comment| serde_json::to_value(comment).unwrap())
            .collect()
    }
}

/// The answer that resumes a task stores which comment it answers, so the
/// pair survives later comments; a later comment by the same person is an
/// ordinary one.
#[tokio::test]
async fn an_answer_stores_the_question_it_answers() {
    let task = in_progress("answer-link", &[], 2, false).await;
    task.ask(task.developer).await;
    task.engine
        .resume_issue(task.issue, "a larger diff is fine")
        .await
        .unwrap();
    task.engine
        .comment(
            task.issue,
            AuthorType::Human,
            None,
            "and keep the tests green",
            false,
        )
        .await
        .unwrap();

    let thread = task.thread().await;
    let by = |author: &str| -> Vec<&serde_json::Value> {
        thread
            .iter()
            .filter(|c| c["author_type"] == author)
            .collect()
    };
    let (asked, people) = (by("agent"), by("human"));
    assert_eq!((asked.len(), people.len()), (1, 2), "{thread:?}");
    let (question, answer, later) = (asked[0], people[0], people[1]);
    assert_eq!(answer["answers_comment_id"], question["id"], "{answer}");
    assert!(later["answers_comment_id"].is_null(), "{later}");
    assert!(question["answers_comment_id"].is_null(), "{question}");
    task.clean_up();
}

/// A task the server stopped resumes without a word: no comment is written,
/// so nothing claims to answer the reason.
#[tokio::test]
async fn a_resume_with_no_answer_writes_no_comment() {
    let task = in_progress("answer-empty", &[], 2, false).await;
    task.engine
        .comment(
            task.issue,
            AuthorType::Server,
            None,
            "The harness could not start.",
            true,
        )
        .await
        .unwrap();
    task.engine
        .transition(task.issue, IssueEvent::Blocked)
        .await
        .unwrap();
    task.engine.resume_issue(task.issue, "  ").await.unwrap();

    let thread = task.thread().await;
    assert!(
        thread.iter().all(|c| c["author_type"] != "human"),
        "{thread:?}"
    );
    task.clean_up();
}
