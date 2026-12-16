//! A comment sent with the resume action on a Blocked task: it is stored,
//! the task resumes as the plain Resume would, and the agent that starts
//! reads it. Refused, writing nothing, where the plain Resume is not offered.

use super::repo_less::{fixture, task};
use super::{CommentResumed, Engine, RunCompletion};
use crate::api::run_comments;
use crate::mentions::Commenter;
use crate::model::Issue;
use crate::services::decisions::NewDecision;
use crate::services::{DecisionService, IssueService, RunService};
use chrono::{Duration, Utc};
use hulahoop_core::{AuthorType, IssueEvent};
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

const STEER: &str = "Keep the old column names; the export reads them.";

/// A task with no repository and its Developer.
struct Task {
    directory: PathBuf,
    engine: Engine,
    workspace: Uuid,
    issue: Uuid,
    developer: Uuid,
}

async fn in_progress(tag: &str) -> Task {
    let (directory, engine, workspace, developer) = fixture(tag).await;
    let issue = task(&engine, workspace, 3).await;
    Task {
        directory,
        engine,
        workspace,
        issue,
        developer,
    }
}

/// The Developer's run failed, so the task is Blocked with the server's
/// note on that run pinned.
async fn blocked_by_a_failed_run(tag: &str) -> (Task, Uuid) {
    let task = in_progress(tag).await;
    let run = task
        .engine
        .start_run(task.issue, Some(task.developer), None)
        .await
        .unwrap();
    let failed: RunCompletion =
        serde_json::from_value(serde_json::json!({ "status": "failed", "error": "boom" })).unwrap();
    task.engine.complete_run(run.id, failed).await.unwrap();
    assert_eq!(task.issue().await.status, "blocked");
    (task, run.id)
}

impl Task {
    async fn issue(&self) -> Issue {
        IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap()
    }

    async fn comments(&self) -> i64 {
        sqlx::query_scalar("select count(*) from comments where issue_id = ?")
            .bind(self.issue)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// Every comment's `(author_type, author_id, body)`, oldest first.
    async fn thread(&self) -> Vec<(String, Option<String>, String)> {
        sqlx::query_as(
            "select author_type, author_id, body from comments where issue_id = ? order by created_at, rowid",
        )
        .bind(self.issue)
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// A succeeded run of the Developer, as a turn that ended leaves it.
    async fn finished_run(&self) -> Uuid {
        let run = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
            .bind(run).bind(self.issue).bind(self.developer).bind(Utc::now())
            .execute(&self.engine.db.pool).await.unwrap();
        run
    }

    async fn pin_and_block(&self, author: AuthorType, body: &str, run: Option<Uuid>) {
        self.engine
            .comment_on_run(self.issue, author, None, body, true, run)
            .await
            .unwrap();
        self.engine
            .transition(self.issue, IssueEvent::Blocked)
            .await
            .unwrap();
    }

    /// The Developer's turn ended in a question.
    async fn asked(&self) {
        let run = self.finished_run().await;
        self.pin_and_block(AuthorType::Agent, "Which date format?", Some(run))
            .await;
    }

    /// The Developer's turn ended and its reading stopped the task: the
    /// server's note on the run is pinned and the reading was acted on.
    async fn stopped_by_a_reading(&self) {
        let run = self.finished_run().await;
        let decisions = DecisionService::new(&self.engine.db);
        let decision = decisions
            .record(NewDecision {
                run_id: run,
                issue_id: self.issue,
                kind: "turn_ending",
                answer: Some("could_not_do"),
                probability: Some(0.9),
                marker: None,
                model: "typesafe/jev-1.14",
                latency_ms: 40,
                cost_usd: None,
                error: None,
            })
            .await
            .unwrap();
        decisions.mark_used(decision).await.unwrap();
        self.pin_and_block(
            AuthorType::Server,
            "Developer's turn ended, read as unable to go on.",
            Some(run),
        )
        .await;
        let issue = self.issue().await;
        assert!(
            self.engine.stopped_turn(&issue).await.unwrap().is_some(),
            "the set-up is a stopped reading"
        );
    }

    async fn send(&self, body: &str) -> anyhow::Result<CommentResumed> {
        self.engine
            .comment_and_resume(self.issue, Commenter::Person(None), body)
            .await
    }

    async fn offered(&self) -> bool {
        let issue = self.issue().await;
        self.engine.resume_offered(&issue).await.unwrap()
    }

    fn clean_up(self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// Done when, item 1: the run Resume would start (the failed agent) starts,
/// and the comment is in that run's input.
#[tokio::test]
async fn a_comment_sent_with_resume_starts_the_failed_agent_which_reads_it() {
    let (task, failed) = blocked_by_a_failed_run("comment-resume-starts").await;
    assert!(task.offered().await);

    let sent = task.send(STEER).await.unwrap();

    assert!(sent.resumed);
    assert_eq!(sent.note, None);
    let again = RunService::new(&task.engine.db)
        .live_on(task.issue)
        .await
        .unwrap()
        .expect("the failed agent started again");
    assert_ne!(again.id, failed);
    assert_eq!(again.agent_id, task.developer);
    let input = run_comments(&task.engine, task.issue, again.id)
        .await
        .unwrap();
    assert!(
        input.iter().any(|comment| comment.body == STEER),
        "{:?}",
        input.iter().map(|c| &c.body).collect::<Vec<_>>()
    );
    let stored = task.thread().await;
    assert!(stored.contains(&("human".to_string(), None, STEER.to_string())));
    assert_eq!(task.issue().await.status, "in_progress");
    task.clean_up();
}

/// Done when, item 2: the same comment sent the ordinary way starts no run.
#[tokio::test]
async fn the_same_comment_sent_the_ordinary_way_starts_no_run() {
    let (task, _) = blocked_by_a_failed_run("comment-resume-ordinary").await;

    task.engine
        .human_comment(task.issue, None, STEER)
        .await
        .unwrap();

    assert_eq!(task.issue().await.status, "blocked");
    let live = RunService::new(&task.engine.db)
        .live_on(task.issue)
        .await
        .unwrap();
    assert!(live.is_none(), "{live:?}");
    task.clean_up();
}

/// Done when, item 3: on an agent's question the action is refused and no
/// comment is written.
#[tokio::test]
async fn it_is_refused_on_an_agents_question_and_writes_nothing() {
    let task = in_progress("comment-resume-asked").await;
    task.asked().await;
    let before = task.comments().await;

    let refused = task.send(STEER).await.err().expect("refused").to_string();

    assert!(
        refused.contains("answer the agent's question instead"),
        "{refused}"
    );
    assert_eq!(task.comments().await, before);
    assert_eq!(task.issue().await.status, "blocked");
    assert!(!task.offered().await);
    task.clean_up();
}

/// Done when, item 3: on a stopped reading the action is refused and no
/// comment is written.
#[tokio::test]
async fn it_is_refused_on_a_stopped_reading_and_writes_nothing() {
    let task = in_progress("comment-resume-stopped").await;
    task.stopped_by_a_reading().await;
    let before = task.comments().await;

    let refused = task.send(STEER).await.err().expect("refused").to_string();

    assert!(
        refused.contains(
            "this task waits on a reading of a turn; answer the agent or pass the turn instead"
        ),
        "{refused}"
    );
    assert_eq!(task.comments().await, before);
    assert_eq!(task.issue().await.status, "blocked");
    assert!(!task.offered().await);
    task.clean_up();
}

/// A blank comment is refused before anything is written.
#[tokio::test]
async fn a_blank_comment_is_refused_and_writes_nothing() {
    let (task, _) = blocked_by_a_failed_run("comment-resume-blank").await;
    let before = task.comments().await;

    let refused = task.send("   ").await.err().expect("refused").to_string();

    assert!(refused.contains("a comment needs words"), "{refused}");
    assert_eq!(task.comments().await, before);
    assert_eq!(task.issue().await.status, "blocked");
    task.clean_up();
}

/// Done when, item 4: a resume that cannot start keeps the comment,
/// `resumed` is false and the note says why. Here the task has used all its
/// runs, so the failed agent cannot start again.
#[tokio::test]
async fn when_the_resume_cannot_start_the_comment_is_kept_and_the_note_says_why() {
    let (task, _) = blocked_by_a_failed_run("comment-resume-capped").await;
    let earlier = Utc::now() - Duration::seconds(60);
    for _ in 1..hulahoop_core::RUNS_PER_ISSUE {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'main','prompt','/tmp','failed','model-x',?)")
            .bind(Uuid::now_v7()).bind(task.issue).bind(task.developer).bind(earlier)
            .execute(&task.engine.db.pool).await.unwrap();
    }
    assert!(task.offered().await, "the plain Resume is offered");

    let sent = task.send(STEER).await.unwrap();

    assert!(!sent.resumed);
    let note = sent.note.expect("the note says why");
    assert!(
        note.starts_with("the comment was kept, but the task could not be resumed: "),
        "{note}"
    );
    assert!(note.contains("clearRunCap"), "{note}");
    let thread = task.thread().await;
    let comment = sqlx::query_scalar::<_, String>("select body from comments where id = ?")
        .bind(sent.comment)
        .fetch_one(&task.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(comment, STEER);
    assert!(thread.contains(&("human".to_string(), None, STEER.to_string())));
    assert!(
        thread
            .iter()
            .any(|(author, _, body)| author == "server" && body == &note),
        "{thread:?}"
    );
    assert_eq!(task.issue().await.status, "blocked");
    task.clean_up();
}

/// The mentions are acted on after the resume, so an agent named in the
/// comment is told it is already working, not that the task is Blocked.
#[tokio::test]
async fn a_mention_is_acted_on_after_the_resume() {
    let (task, _) = blocked_by_a_failed_run("comment-resume-mention").await;

    let sent = task
        .send("@Developer keep the old column names.")
        .await
        .unwrap();

    assert!(sent.resumed);
    let notes: Vec<String> = task
        .thread()
        .await
        .into_iter()
        .filter(|(author, id, _)| author == "server" && id.is_none())
        .map(|(_, _, body)| body)
        .filter(|body| body.starts_with("Notified Developer"))
        .collect();
    assert_eq!(
        notes,
        vec![
            "Notified Developer: it is working on this now and will see this on its next turn"
                .to_string()
        ]
    );
    task.clean_up();
}

/// The offer follows the plain Resume: there for a failed run's note and
/// for a task a person blocked with a status to return to; not on a task
/// that is not Blocked, nor on a parent its sub-tasks block.
#[tokio::test]
async fn resume_offered_follows_the_plain_resume() {
    let blocked = in_progress("comment-resume-offered").await;
    assert!(!blocked.offered().await, "not Blocked");
    let refused = blocked
        .send(STEER)
        .await
        .err()
        .expect("refused")
        .to_string();
    assert!(
        refused.contains("TSK-3 is In progress, not Blocked"),
        "{refused}"
    );

    sqlx::query(
        "update issues set status = 'blocked', status_before_blocked = 'in_progress' where id = ?",
    )
    .bind(blocked.issue)
    .execute(&blocked.engine.db.pool)
    .await
    .unwrap();
    assert!(blocked.offered().await, "blocked by a person, with no pin");

    let parent = task(&blocked.engine, blocked.workspace, 4).await;
    sqlx::query("update issues set status = 'blocked', status_before_blocked = null, pinned_comment_id = null where id = ?")
        .bind(parent)
        .execute(&blocked.engine.db.pool)
        .await
        .unwrap();
    sqlx::query("insert into issue_links (issue_id, linked_id, kind, position, created_at) values (?, ?, 'part_of', 0, ?)")
        .bind(blocked.issue)
        .bind(parent)
        .bind(Utc::now())
        .execute(&blocked.engine.db.pool)
        .await
        .unwrap();
    let parent_row = IssueService::new(&blocked.engine.db)
        .get(parent)
        .await
        .unwrap();
    assert!(blocked
        .engine
        .blocked_by_sub_tasks(&parent_row)
        .await
        .unwrap());
    assert!(!blocked.engine.resume_offered(&parent_row).await.unwrap());
    blocked.clean_up();

    let (failed, _) = blocked_by_a_failed_run("comment-resume-offered-failed").await;
    assert!(failed.offered().await, "a failed run's note");
    failed.clean_up();
}
