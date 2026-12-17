//! A turn a person's comment or answer started opens with the agent's first
//! words, shown on the task as a reply to that comment while the run is still
//! running. A turn the workflow started, a comment on a task whose run is
//! already live, and Lumi's comments get no reply.

use super::repo_less::{fixture, task};
use super::{Engine, RunCompletion};
use crate::mentions::Commenter;
use crate::model::{Comment, Run};
use crate::services::RunService;
use chrono::Utc;
use hulahoop_core::{AuthorType, IssueEvent};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

const FIRST: &str = "I read your answer: ISO dates. I will change the export's format first.";
const LATER: &str = "Now the tests.";

/// A task with no repository and its Developer.
struct Task {
    directory: PathBuf,
    engine: Engine,
    issue: Uuid,
    developer: Uuid,
}

async fn in_progress(tag: &str) -> Task {
    let (directory, engine, workspace, developer) = fixture(tag).await;
    let issue = task(&engine, workspace, 7).await;
    Task {
        directory,
        engine,
        issue,
        developer,
    }
}

impl Task {
    /// The Developer's turn ended in a question: the task is Blocked with it
    /// pinned.
    async fn asked(&self) {
        let run = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
            .bind(run).bind(self.issue).bind(self.developer).bind(Utc::now())
            .execute(&self.engine.db.pool).await.unwrap();
        self.engine
            .comment_on_run(
                self.issue,
                AuthorType::Agent,
                None,
                "Which date format?",
                true,
                Some(run),
            )
            .await
            .unwrap();
        self.engine
            .transition(self.issue, IssueEvent::Blocked)
            .await
            .unwrap();
    }

    /// A person moved the task to Blocked from In progress; nothing is pinned.
    async fn blocked_by_a_person(&self) {
        sqlx::query(
            "update issues set status = 'blocked', status_before_blocked = 'in_progress', pinned_comment_id = null where id = ?",
        )
        .bind(self.issue)
        .execute(&self.engine.db.pool)
        .await
        .unwrap();
    }

    /// The Developer's earlier turn is over and it has been served, so the
    /// task waits on nobody.
    async fn served(&self) {
        sqlx::query("update issues set turn_served = ? where id = ?")
            .bind(json!([self.developer.to_string()]).to_string())
            .bind(self.issue)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn live(&self) -> Run {
        RunService::new(&self.engine.db)
            .live_on(self.issue)
            .await
            .unwrap()
            .expect("a live run")
    }

    /// The runner claimed the live run: it is running.
    async fn running(&self) -> Run {
        let run = self.live().await;
        sqlx::query("update runs set status = 'running' where id = ?")
            .bind(run.id)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        RunService::new(&self.engine.db)
            .find(run.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn first_words(&self, run: Uuid, text: &str) {
        self.engine
            .append_event(run, "first_words", json!({ "text": text }))
            .await
            .unwrap();
    }

    /// Every comment on the task, oldest first.
    async fn comments(&self) -> Vec<Comment> {
        sqlx::query_as("select * from comments where issue_id = ? order by created_at, rowid")
            .bind(self.issue)
            .fetch_all(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// The comments that reply to another.
    async fn replies(&self) -> Vec<Comment> {
        self.comments()
            .await
            .into_iter()
            .filter(|comment| comment.replies_to_comment_id.is_some())
            .collect()
    }

    /// The newest comment a person wrote.
    async fn persons_comment(&self) -> Uuid {
        self.comments()
            .await
            .into_iter()
            .rev()
            .find(|comment| comment.author_type == AuthorType::Human.as_str())
            .expect("a person's comment")
            .id
    }

    /// The stamped run's first words become one reply to `comment`, and a
    /// second event adds nothing.
    async fn replies_once_to(&self, comment: Uuid) {
        let run = self.running().await;
        assert_eq!(run.reply_to_comment_id, Some(comment), "the run is stamped");

        self.first_words(run.id, FIRST).await;

        assert_eq!(self.live().await.id, run.id, "the run is still running");
        let replies = self.replies().await;
        assert_eq!(replies.len(), 1, "{replies:?}");
        let reply = &replies[0];
        assert_eq!(reply.body, FIRST, "the agent's words, unchanged");
        assert_eq!(reply.author_type, AuthorType::Agent.as_str());
        assert_eq!(reply.author_id, Some(self.developer.to_string()));
        assert_eq!(reply.run_id, Some(run.id));
        assert_eq!(reply.replies_to_comment_id, Some(comment));

        self.first_words(run.id, LATER).await;
        assert_eq!(self.replies().await.len(), 1, "a second event adds nothing");
    }

    fn clean_up(self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// Done when 1: a person answers a blocked task's question; the new run
/// carries the answer, and its first words are one reply to it.
#[tokio::test]
async fn an_answer_s_run_replies_to_the_answer_once() {
    let task = in_progress("first-words-answer").await;
    task.asked().await;

    task.engine
        .resume_issue(task.issue, "ISO dates, please.")
        .await
        .unwrap();

    let answer = task.persons_comment().await;
    task.replies_once_to(answer).await;
    task.clean_up();
}

/// Done when 2: the same for a comment a person sends with resume.
#[tokio::test]
async fn a_comment_sent_with_resume_gets_one_reply() {
    let task = in_progress("first-words-comment-resume").await;
    task.blocked_by_a_person().await;

    let sent = task
        .engine
        .comment_and_resume(
            task.issue,
            Commenter::Person(None),
            "Go on; keep the old column names.",
        )
        .await
        .unwrap();

    assert!(sent.resumed);
    task.replies_once_to(sent.comment).await;
    task.clean_up();
}

/// Done when 2: the same for a person's comment that mentions the agent the
/// status owes a turn.
#[tokio::test]
async fn a_comment_that_mentions_the_agent_gets_one_reply() {
    let task = in_progress("first-words-mention").await;
    task.served().await;

    let comment = task
        .engine
        .human_comment(
            task.issue,
            None,
            "@Developer the export also needs a header.",
        )
        .await
        .unwrap();

    assert_eq!(
        task.live().await.agent_id,
        task.developer,
        "the mention started a turn"
    );
    task.replies_once_to(comment).await;
    task.clean_up();
}

/// Done when 3: a run the workflow started has no stamp, and its first
/// words add nothing; the task's comments are unchanged until its closing
/// message.
#[tokio::test]
async fn a_run_the_workflow_started_gets_no_reply() {
    let task = in_progress("first-words-workflow").await;
    task.engine
        .start_run(task.issue, Some(task.developer), None)
        .await
        .unwrap();
    let run = task.running().await;
    assert_eq!(run.reply_to_comment_id, None);
    let before = task.comments().await.len();

    task.first_words(run.id, FIRST).await;

    assert_eq!(task.comments().await.len(), before);
    let done: RunCompletion = serde_json::from_value(json!({
        "status": "succeeded",
        "body": "Changed the export to ISO dates.",
    }))
    .unwrap();
    task.engine.complete_run(run.id, done).await.unwrap();
    let after = task.comments().await;
    let bodies: Vec<&str> = after[before..].iter().map(|c| c.body.as_str()).collect();
    assert!(
        bodies.contains(&"Changed the export to ISO dates."),
        "{bodies:?}"
    );
    assert!(!bodies.contains(&FIRST), "{bodies:?}");
    assert!(task.replies().await.is_empty());
    task.clean_up();
}

/// Done when 4: a comment, mentioning the agent, on a task whose run is
/// already live stamps nothing.
#[tokio::test]
async fn a_comment_on_a_task_whose_run_is_live_stamps_nothing() {
    let task = in_progress("first-words-live").await;
    task.engine
        .start_run(task.issue, Some(task.developer), None)
        .await
        .unwrap();
    let run = task.running().await;

    task.engine
        .human_comment(
            task.issue,
            None,
            "@Developer the export also needs a header.",
        )
        .await
        .unwrap();

    let after = task.live().await;
    assert_eq!(after.id, run.id);
    assert_eq!(after.reply_to_comment_id, None);
    task.first_words(run.id, FIRST).await;
    assert!(task.replies().await.is_empty());
    task.clean_up();
}

/// Lumi's comment sent with resume starts a run with no stamp.
#[tokio::test]
async fn a_comment_of_lumi_s_sent_with_resume_stamps_nothing() {
    let task = in_progress("first-words-lumi").await;
    task.blocked_by_a_person().await;
    let acts_for = task.engine.db.local_user_id().await.unwrap();

    let sent = task
        .engine
        .comment_and_resume(
            task.issue,
            Commenter::Lumi { acts_for },
            "Resuming as asked in chat.",
        )
        .await
        .unwrap();

    assert!(sent.resumed);
    let run = task.running().await;
    assert_eq!(run.reply_to_comment_id, None);
    task.first_words(run.id, FIRST).await;
    assert!(task.replies().await.is_empty());
    task.clean_up();
}
