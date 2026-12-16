//! A person answers an agent's question and sends the task on without a turn:
//! the agent that asked does not run, the answer stays on the task for the
//! next agent to read, and the task goes where the asker's finished turn would
//! have sent it.

use super::Engine;
use crate::api::blocked_answer;
use crate::db::Db;
use crate::model::{Comment, Issue};
use crate::services::{CommentService, IssueService, RunService};
use chrono::{DateTime, Duration, Utc};
use hulahoop_core::runspec::BlockedAnswer;
use hulahoop_core::{AuthorType, IssueEvent};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// To do names the Architect, then the Test Author; In progress the
/// Developer; In review the Reviewer.
const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: @Architect, @Test Author\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: To do\n\n## In review\n\nUsers: @Reviewer\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

const QUESTION: &str = "Should the importer keep rows with no date?";
const ANSWER: &str = "Keep them, dated the day they were imported.";
/// The answer as `write_answer` keeps it, as for an ordinary answer.
const ANSWERED: &str = "Answer to \"Should the importer keep rows with no date?\":\n\nKeep them, dated the day they were imported.";

/// A task with four agents in the workspace, sitting in `status` with that
/// status's agents as its queue and nobody served.
struct Task {
    directory: PathBuf,
    engine: Engine,
    issue: Uuid,
    repo: Uuid,
    architect: Uuid,
    tester: Uuid,
    developer: Uuid,
    reviewer: Uuid,
    now: DateTime<Utc>,
}

async fn task_in(tag: &str, status: &str, queue: &[&str]) -> Task {
    let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, issue) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let agents = [
        (Uuid::now_v7(), "Architect"),
        (Uuid::now_v7(), "Test Author"),
        (Uuid::now_v7(), "Developer"),
        (Uuid::now_v7(), "Reviewer"),
    ];
    let now = Utc::now() - Duration::seconds(30);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Import',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
        .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in agents {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
            .bind(id).bind(repo).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'IMP-4',4,'Importer',?,?,'[]',1,?,?)")
        .bind(issue).bind(workspace).bind(project).bind(repo).bind(status)
        .bind(serde_json::json!(queue).to_string())
        .bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    Task {
        directory,
        engine,
        issue,
        repo,
        architect: agents[0].0,
        tester: agents[1].0,
        developer: agents[2].0,
        reviewer: agents[3].0,
        now,
    }
}

/// In progress, the Developer's turn.
async fn in_progress(tag: &str) -> Task {
    task_in(tag, "in_progress", &["Developer"]).await
}

/// To do, the Architect's turn with the Test Author's still to come.
async fn in_to_do(tag: &str) -> Task {
    task_in(tag, "todo", &["Architect", "Test Author"]).await
}

/// What the task holds, to show a refusal wrote nothing.
#[derive(Debug, PartialEq)]
struct Written {
    comments: usize,
    status: String,
    pin: Option<Uuid>,
    served: String,
    runs: i64,
}

impl Task {
    async fn run_by(&self, agent: Uuid) -> Uuid {
        let run = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
            .bind(run).bind(self.issue).bind(self.repo).bind(agent).bind(self.now)
            .execute(&self.engine.db.pool).await.unwrap();
        run
    }

    /// The agent's turn ends in a question, pinned with the run that asked.
    async fn ask(&self, agent: Uuid) {
        let run = self.run_by(agent).await;
        self.pin_and_block(AuthorType::Agent, QUESTION, Some(run))
            .await;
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

    async fn issue(&self) -> Issue {
        IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap()
    }

    async fn runs_by(&self, agent: Uuid) -> i64 {
        sqlx::query_scalar("select count(*) from runs where issue_id = ? and agent_id = ?")
            .bind(self.issue)
            .bind(agent)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn live_run(&self) -> Option<Uuid> {
        sqlx::query_scalar(
            "select id from runs where issue_id = ? and status in ('queued', 'running')",
        )
        .bind(self.issue)
        .fetch_optional(&self.engine.db.pool)
        .await
        .unwrap()
    }

    async fn live_agent(&self) -> Option<Uuid> {
        let run = self.live_run().await?;
        let run = RunService::new(&self.engine.db).find(run).await.unwrap()?;
        Some(run.agent_id)
    }

    /// What the live run is handed as `blocked_answer`, as `build_spec` hands it.
    async fn handed(&self) -> Option<BlockedAnswer> {
        let run = self.live_run().await.expect("a live run");
        let run = RunService::new(&self.engine.db)
            .find(run)
            .await
            .unwrap()
            .unwrap();
        blocked_answer::hand_over(&self.engine, &self.issue().await, &run)
            .await
            .unwrap()
    }

    async fn thread(&self) -> Vec<Comment> {
        CommentService::new(&self.engine.db)
            .thread(self.issue, false)
            .await
            .unwrap()
    }

    async fn notes(&self) -> Vec<String> {
        self.thread()
            .await
            .into_iter()
            .filter(|comment| comment.author_type == AuthorType::Server.as_str())
            .map(|comment| comment.body)
            .collect()
    }

    async fn written(&self) -> Written {
        let issue = self.issue().await;
        let runs = sqlx::query_scalar("select count(*) from runs where issue_id = ?")
            .bind(self.issue)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
        Written {
            comments: self.thread().await.len(),
            status: issue.status,
            pin: issue.pinned_comment_id,
            served: issue.turn_served,
            runs,
        }
    }

    /// `send_on_as` refuses, with `refusal`, and writes nothing.
    async fn refused(&self, answer: &str, refusal: &str) {
        let before = self.written().await;
        let error = self
            .engine
            .send_on_as(self.issue, answer, None)
            .await
            .expect_err("the send is refused");
        assert_eq!(format!("{error:#}"), refusal);
        assert_eq!(self.written().await, before);
    }

    fn clean_up(self) {
        let _ = fs::remove_dir_all(self.directory);
    }
}

/// The Developer asks in In progress and the answer is sent on: the task goes
/// to In review, where its finished turn would have sent it, the Reviewer
/// starts and the Developer does not run again.
#[tokio::test]
async fn a_sent_on_answer_moves_the_task_to_the_handoff_without_the_asker() {
    let task = in_progress("send-on-handoff").await;
    task.ask(task.developer).await;
    assert_eq!(task.runs_by(task.developer).await, 1);

    let issue = task
        .engine
        .send_on_as(task.issue, ANSWER, None)
        .await
        .unwrap();

    assert_eq!(issue.status, "in_review");
    assert_eq!(task.issue().await.status, "in_review");
    assert_eq!(task.runs_by(task.developer).await, 1);
    assert_eq!(task.live_agent().await, Some(task.reviewer));
    assert!(
        task.notes().await.contains(
            &"Developer did not run: the answer was sent on without a turn, for the next agent to read."
                .to_string()
        ),
        "{:?}",
        task.notes().await
    );
    task.clean_up();
}

/// The answer is on the task, answering the question, and saved as a memory;
/// the next agent reads the pair as `blocked_answer`, even with a person's
/// comment after the answer; the pin goes with that hand-over.
#[tokio::test]
async fn the_sent_on_answer_reaches_the_next_agent_after_a_later_comment() {
    let task = in_progress("send-on-pair").await;
    task.ask(task.developer).await;
    let question = task.issue().await.pinned_comment_id.expect("a pin");

    task.engine
        .send_on_as(task.issue, ANSWER, None)
        .await
        .unwrap();
    assert_eq!(
        task.issue().await.pinned_comment_id,
        Some(question),
        "the pin carries the pair to the next run"
    );
    let answer = CommentService::new(&task.engine.db)
        .answer_to(question)
        .await
        .unwrap()
        .expect("the answer answers the question");
    assert_eq!(answer.body, ANSWERED);
    let remembered: i64 =
        sqlx::query_scalar("select count(*) from memories where source_comment_id = ?")
            .bind(answer.id)
            .fetch_one(&task.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(remembered, 1, "the answer is saved as a memory");

    task.engine
        .human_comment(task.issue, None, "Unrelated remark about the docs")
        .await
        .unwrap();
    assert_eq!(task.live_agent().await, Some(task.reviewer));
    let pair = task.handed().await.expect("the Reviewer reads the pair");
    assert_eq!(pair.question, QUESTION);
    assert_eq!(pair.answer, ANSWERED);
    assert_eq!(pair.note, "");
    assert_eq!(task.issue().await.pinned_comment_id, None);
    task.clean_up();
}

/// The ordinary answer still resumes the agent that asked.
#[tokio::test]
async fn the_ordinary_answer_still_resumes_the_asker() {
    let task = in_progress("send-on-ordinary").await;
    task.ask(task.developer).await;

    task.engine
        .resume_issue_as(task.issue, ANSWER, None)
        .await
        .unwrap();

    assert_eq!(task.issue().await.status, "in_progress");
    assert_eq!(task.live_agent().await, Some(task.developer));
    assert_eq!(task.runs_by(task.developer).await, 2);
    task.clean_up();
}

/// The Architect asks in To do, where the Test Author is still owed a turn:
/// the Test Author starts, the task stays in To do and the Architect does not
/// run.
#[tokio::test]
async fn an_agent_still_owed_a_turn_starts_and_the_asker_does_not() {
    let task = in_to_do("send-on-owed").await;
    task.ask(task.architect).await;

    task.engine
        .send_on_as(task.issue, ANSWER, None)
        .await
        .unwrap();

    assert_eq!(task.issue().await.status, "todo");
    assert_eq!(task.live_agent().await, Some(task.tester));
    assert_eq!(task.runs_by(task.architect).await, 1);
    task.clean_up();
}

/// An agent the sent-on answer mentions is not promised the asker's turn: the
/// asker has none coming.
#[tokio::test]
async fn a_reader_the_sent_on_answer_names_gets_no_note() {
    let task = in_to_do("send-on-named").await;
    task.ask(task.architect).await;

    task.engine
        .send_on_as(task.issue, "@Test Author keep the undated rows.", None)
        .await
        .unwrap();

    assert_eq!(task.live_agent().await, Some(task.tester));
    let answer = task
        .thread()
        .await
        .into_iter()
        .find(|comment| comment.answers_comment_id.is_some())
        .expect("an answer comment");
    assert!(
        answer.mentions.contains(&task.tester.to_string()),
        "the answer's mentions are stored: {}",
        answer.mentions
    );
    let pair = task.handed().await.expect("the Test Author reads the pair");
    assert_eq!(pair.note, "");
    task.clean_up();
}

/// A server note is not a question an agent asked.
#[tokio::test]
async fn a_server_note_is_refused_and_nothing_is_written() {
    let task = in_progress("send-on-note").await;
    task.pin_and_block(AuthorType::Server, "The task reached its turn limit.", None)
        .await;

    task.refused(
        ANSWER,
        "nothing was asked; resume the task, or use pass_turn for a stopped turn",
    )
    .await;
    task.clean_up();
}

/// A question that proposes a split is answered on the split.
#[tokio::test]
async fn an_open_split_proposal_is_refused_and_nothing_is_written() {
    let task = in_progress("send-on-split").await;
    task.ask(task.developer).await;
    let issue = task.issue().await;
    sqlx::query("insert into split_proposals (id, workspace_id, issue_id, comment_id, reason, entries, created_at) values (?,?,?,?, 'The parts ship apart.', '[]', ?)")
        .bind(Uuid::now_v7()).bind(issue.workspace_id).bind(task.issue)
        .bind(issue.pinned_comment_id.expect("a pin")).bind(task.now)
        .execute(&task.engine.db.pool).await.unwrap();

    task.refused(
        ANSWER,
        "the question proposes a split; accept or reject the split",
    )
    .await;
    task.clean_up();
}

/// An answer needs words, before anything else is checked.
#[tokio::test]
async fn a_blank_answer_is_refused_and_nothing_is_written() {
    let task = in_progress("send-on-blank").await;
    task.ask(task.developer).await;

    task.refused("  \n ", "an answer needs words").await;
    task.clean_up();
}

/// The offer names the asker, the agent that starts and the status the task
/// will be in, as people read them.
#[tokio::test]
async fn the_offer_says_who_starts_and_where_the_task_goes() {
    let handoff = in_progress("send-on-offer-handoff").await;
    handoff.ask(handoff.developer).await;
    let offer = handoff
        .engine
        .send_on_offer(&handoff.issue().await)
        .await
        .unwrap()
        .expect("an agent's question can be sent on");
    assert_eq!(offer.asker, "Developer");
    assert_eq!(offer.next_agent.as_deref(), Some("Reviewer"));
    assert_eq!(offer.status, "In review");
    handoff.clean_up();

    let owed = in_to_do("send-on-offer-owed").await;
    owed.ask(owed.architect).await;
    let offer = owed
        .engine
        .send_on_offer(&owed.issue().await)
        .await
        .unwrap()
        .expect("an agent's question can be sent on");
    assert_eq!(offer.asker, "Architect");
    assert_eq!(offer.next_agent.as_deref(), Some("Test Author"));
    assert_eq!(offer.status, "To do");
    owed.clean_up();
}

/// Nothing is offered on a server note, nor on a task that is not blocked.
#[tokio::test]
async fn nothing_is_offered_without_an_agents_question() {
    let task = in_progress("send-on-offer-none").await;
    let offer = task
        .engine
        .send_on_offer(&task.issue().await)
        .await
        .unwrap();
    assert!(offer.is_none(), "not blocked: {offer:?}");

    task.pin_and_block(AuthorType::Server, "The task reached its turn limit.", None)
        .await;
    let offer = task
        .engine
        .send_on_offer(&task.issue().await)
        .await
        .unwrap();
    assert!(offer.is_none(), "a server note: {offer:?}");
    task.clean_up();
}
