//! A person's answer to an agent's question that mentions an agent the task's
//! status names gives that agent the next turn; the agent that asked follows.
//! A mention in an ordinary comment, or in an answer the server worded, names
//! nobody.

use super::Engine;
use crate::api::blocked_answer;
use crate::db::Db;
use crate::model::{Comment, Issue};
use crate::services::{CommentService, IssueService, RunService};
use chrono::{DateTime, Duration, Utc};
use hulahoop_core::runspec::{named_in_answer_note, BlockedAnswer, OWN_QUESTION_NOTE};
use hulahoop_core::{AuthorType, IssueEvent};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// To do names the Architect, then the Test Author. The Developer is in the
/// workspace and has no turn in To do.
const TWO: &str = "@Architect, @Test Author";
/// To do names all three agents.
const THREE: &str = "@Architect, @Test Author, @Developer";

fn document(to_do: &str) -> String {
    format!("# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: {to_do}\n\nNext: In progress\n\n## In progress\n\nUsers: human\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: To do\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n")
}

const QUESTION: &str = "May the export skip archived rows?";

/// A task in To do with three agents in the workspace.
struct Task {
    directory: PathBuf,
    engine: Engine,
    issue: Uuid,
    repo: Uuid,
    architect: Uuid,
    tester: Uuid,
    developer: Uuid,
    now: DateTime<Utc>,
}

/// `to_do` is the `Users:` of To do; `served` the agents, by name, that have
/// had their turn before the question.
async fn in_to_do(tag: &str, to_do: &str, served: &[&str]) -> Task {
    let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, issue) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (architect, tester, developer) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(30);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Route',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
        .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [
        (architect, "Architect"),
        (tester, "Test Author"),
        (developer, "Developer"),
    ] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
            .bind(id).bind(repo).bind(now).execute(&db.pool).await.unwrap();
    }
    let id_of = |name: &str| match name {
        "Architect" => architect.to_string(),
        "Test Author" => tester.to_string(),
        _ => developer.to_string(),
    };
    let served: Vec<String> = served.iter().map(|name| id_of(name)).collect();
    let queue: Vec<&str> = to_do
        .split(", ")
        .map(|name| name.trim_start_matches('@'))
        .collect();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'EX-7',7,'Export','todo',?,?,1,?,?)")
        .bind(issue).bind(workspace).bind(project).bind(repo)
        .bind(serde_json::json!(queue).to_string())
        .bind(serde_json::json!(served).to_string())
        .bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine
        .set_workflow(workspace, &document(to_do))
        .await
        .unwrap();
    Task {
        directory,
        engine,
        issue,
        repo,
        architect,
        tester,
        developer,
        now,
    }
}

impl Task {
    async fn run_by(&self, agent: Uuid) -> Uuid {
        let run = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
            .bind(run).bind(self.issue).bind(self.repo).bind(agent).bind(self.now)
            .execute(&self.engine.db.pool).await.unwrap();
        run
    }

    /// The agent's turn ends in a question: the question is pinned with the
    /// run that asked it, and the task goes to Blocked.
    async fn ask(&self, agent: Uuid) {
        let run = self.run_by(agent).await;
        self.engine
            .comment_on_run(
                self.issue,
                AuthorType::Agent,
                None,
                QUESTION,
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

    async fn answer(&self, text: &str) {
        self.engine.answer_as(self.issue, text, None).await.unwrap();
    }

    async fn issue(&self) -> Issue {
        IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap()
    }

    /// The run queued or running on the task, if any.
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

    /// The live run ends `done`: it is over, and the status hands on.
    async fn finish_done(&self) {
        let agent = self.live_agent().await.expect("a live run");
        self.finish_live_run().await;
        self.engine
            .advance_after_turn(self.issue, agent)
            .await
            .unwrap();
    }

    async fn finish_live_run(&self) {
        sqlx::query("update runs set status = 'succeeded' where issue_id = ? and status in ('queued', 'running')")
            .bind(self.issue)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn thread(&self) -> Vec<Comment> {
        CommentService::new(&self.engine.db)
            .thread(self.issue, false)
            .await
            .unwrap()
    }

    /// The server's comments, oldest first.
    async fn notes(&self) -> Vec<String> {
        self.thread()
            .await
            .into_iter()
            .filter(|comment| comment.author_type == AuthorType::Server.as_str())
            .map(|comment| comment.body)
            .collect()
    }

    /// The comment that answered the question.
    async fn answer_comment(&self) -> Comment {
        self.thread()
            .await
            .into_iter()
            .find(|comment| comment.answers_comment_id.is_some())
            .expect("an answer comment")
    }

    /// The task's head was judged by a run of `judge`.
    async fn judge_head(&self, judge: Uuid) {
        let head = self.run_by(self.developer).await;
        let reviewer = self.run_by(judge).await;
        sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'approved','Looks right.',?)")
            .bind(Uuid::now_v7()).bind(self.issue).bind(head).bind(reviewer).bind(self.now)
            .execute(&self.engine.db.pool).await.unwrap();
        sqlx::query("update issues set current_run_id = ? where id = ?")
            .bind(head)
            .bind(self.issue)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    fn clean_up(self) {
        let _ = fs::remove_dir_all(self.directory);
    }
}

fn taken(name: &str, asker: &str) -> String {
    format!("{name} takes the next turn, as the answer names it; {asker} follows per WORKFLOWS.md")
}

/// The Architect is named in the Test Author's answer: it runs first with the
/// pair and the named note, then the Test Author with its own-question note.
#[tokio::test]
async fn an_answer_naming_the_architect_starts_it_and_then_the_asker() {
    let task = in_to_do("route-named", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    task.answer("The design changed. @Architect first update the plan.")
        .await;

    assert_eq!(task.live_agent().await, Some(task.architect));
    let pair = task
        .handed()
        .await
        .expect("the Architect is handed the pair");
    assert_eq!(pair.question, QUESTION);
    assert!(
        pair.answer
            .contains("The design changed. @Architect first update the plan."),
        "{pair:?}"
    );
    assert_eq!(pair.note, named_in_answer_note("Test Author"));
    assert!(
        task.issue().await.pinned_comment_id.is_some(),
        "the asker has not read the answer yet"
    );
    assert!(
        task.notes()
            .await
            .contains(&taken("Architect", "Test Author")),
        "{:?}",
        task.notes().await
    );
    let answer = task.answer_comment().await;
    assert!(
        answer.mentions.contains(&task.architect.to_string()),
        "{}",
        answer.mentions
    );

    task.finish_done().await;
    assert_eq!(task.live_agent().await, Some(task.tester));
    let pair = task
        .handed()
        .await
        .expect("the Test Author is handed the pair");
    assert_eq!(pair.question, QUESTION);
    assert_eq!(pair.note, OWN_QUESTION_NOTE);
    assert_eq!(task.issue().await.pinned_comment_id, None);
    task.clean_up();
}

/// No mention: the asker resumes, as it always did.
#[tokio::test]
async fn an_answer_with_no_mention_resumes_the_asker() {
    let task = in_to_do("route-none", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    task.answer("Keep the plan as it is.").await;

    assert_eq!(task.live_agent().await, Some(task.tester));
    assert_eq!(task.notes().await, Vec::<String>::new());
    let pair = task.handed().await.expect("the pair");
    assert_eq!(pair.note, OWN_QUESTION_NOTE);
    assert_eq!(task.issue().await.pinned_comment_id, None);
    task.clean_up();
}

/// The Developer has no turn in To do: the answer resumes the asker and says
/// why the Developer did not start.
#[tokio::test]
async fn an_answer_naming_an_agent_outside_the_status_resumes_the_asker() {
    let task = in_to_do("route-outside", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    task.answer("@Developer should look at the exporter.").await;

    assert_eq!(task.live_agent().await, Some(task.tester));
    assert!(
        task.notes().await.contains(
            &"Developer has no turn in To do per WORKFLOWS.md, so the answer resumes Test Author; Developer will see this when it next works the task".to_string()
        ),
        "{:?}",
        task.notes().await
    );
    task.clean_up();
}

/// A comment is not an answer: its mention on a Blocked task starts nothing
/// and gets the note a mention has always had.
#[tokio::test]
async fn a_comment_naming_an_agent_on_a_blocked_task_starts_nothing() {
    let task = in_to_do("route-comment", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    let pinned = task.issue().await.pinned_comment_id;
    task.engine
        .human_comment(task.issue, None, "@Architect please look")
        .await
        .unwrap();

    let issue = task.issue().await;
    assert_eq!(task.live_agent().await, None);
    assert_eq!(issue.status, "blocked");
    assert_eq!(issue.pinned_comment_id, pinned);
    assert_eq!(
        task.notes().await,
        vec!["Notified Architect: the task is Blocked, so nothing starts; it will see this when it next works the task".to_string()]
    );
    task.clean_up();
}

/// The Architect asks before anyone served and the answer names the Test
/// Author: the Test Author goes first. A request for changes afterwards
/// starts from the document's first agent again.
#[tokio::test]
async fn an_agent_named_after_the_asker_goes_first_and_a_rework_starts_the_first_agent() {
    let task = in_to_do("route-after", TWO, &[]).await;
    task.ask(task.architect).await;
    task.answer("@Test Author write the failing case first.")
        .await;

    assert_eq!(task.live_agent().await, Some(task.tester));
    assert_eq!(
        task.issue().await.turn_queue,
        r#"["Test Author","Architect"]"#
    );
    task.finish_live_run().await;
    task.engine.hand_back_for_rework(task.issue).await.unwrap();

    assert_eq!(
        task.issue().await.turn_queue,
        r#"["Architect","Test Author"]"#
    );
    assert_eq!(task.live_agent().await, Some(task.architect));
    task.clean_up();
}

/// The same answer, and the Test Author's turn ends `done`: the Architect,
/// who asked, follows.
#[tokio::test]
async fn an_agent_named_after_the_asker_is_followed_by_the_asker() {
    let task = in_to_do("route-after-done", TWO, &[]).await;
    task.ask(task.architect).await;
    task.answer("@Test Author write the failing case first.")
        .await;
    assert_eq!(task.live_agent().await, Some(task.tester));

    task.finish_done().await;
    assert_eq!(task.live_agent().await, Some(task.architect));
    task.clean_up();
}

/// A person's later remark does not replace the answer in the pair.
#[tokio::test]
async fn the_answer_is_handed_over_even_after_a_later_comment() {
    let task = in_to_do("route-later", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    task.answer("Archived rows stay out. @Architect note it in the plan.")
        .await;
    task.engine
        .human_comment(task.issue, None, "Unrelated remark")
        .await
        .unwrap();

    assert_eq!(task.live_agent().await, Some(task.architect));
    let pair = task.handed().await.expect("the pair");
    assert!(pair.answer.contains("Archived rows stay out."), "{pair:?}");
    assert!(!pair.answer.contains("Unrelated remark"), "{pair:?}");
    task.clean_up();
}

/// Two agents of the status named: the first goes, the second is told who.
#[tokio::test]
async fn a_second_named_agent_is_told_who_goes_first() {
    let task = in_to_do("route-second", THREE, &["Architect", "Test Author"]).await;
    task.ask(task.developer).await;
    task.answer("@Architect and @Test Author, look at this.")
        .await;

    assert_eq!(task.live_agent().await, Some(task.architect));
    let notes = task.notes().await;
    assert!(
        notes.contains(&taken("Architect", "Developer")),
        "{notes:?}"
    );
    assert!(
        notes.contains(
            &"Notified Test Author: Architect takes the next turn; Test Author will see this on its next turn".to_string()
        ),
        "{notes:?}"
    );
    task.clean_up();
}

/// An answer that names the agent that asked is a plain answer.
#[tokio::test]
async fn an_answer_naming_the_asker_writes_no_note() {
    let task = in_to_do("route-self", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    task.answer("@Test Author go on").await;

    assert_eq!(task.live_agent().await, Some(task.tester));
    assert_eq!(task.notes().await, Vec::<String>::new());
    task.clean_up();
}

/// The named agent already judged the task's head: it is passed over, says
/// so, and the asker continues.
#[tokio::test]
async fn a_named_agent_that_already_judged_the_work_is_passed_over() {
    let task = in_to_do("route-judged", TWO, &[]).await;
    task.judge_head(task.tester).await;
    task.ask(task.architect).await;
    task.answer("@Test Author check the new case.").await;

    let notes = task.notes().await;
    let taken_at = notes
        .iter()
        .position(|note| *note == taken("Test Author", "Architect"));
    let judged_at = notes.iter().position(|note| {
        note == "Test Author has already judged this work, so it does not run again; Architect continues"
    });
    assert!(
        taken_at.is_some() && judged_at.is_some() && taken_at < judged_at,
        "{notes:?}"
    );
    assert_eq!(task.live_agent().await, Some(task.architect));
    task.clean_up();
}

/// A tool folder's answer is worded by the server: an `@` in a path is not a
/// mention, so the asker resumes.
#[tokio::test]
async fn a_server_worded_answer_is_not_read_for_mentions() {
    let task = in_to_do("route-server", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    task.engine
        .resume_worded_by_server(task.issue, "`@Architect/tools`: approved", None)
        .await
        .unwrap();

    assert_eq!(task.live_agent().await, Some(task.tester));
    let notes = task.notes().await;
    assert!(
        !notes
            .iter()
            .any(|note| note.contains("takes the next turn")),
        "{notes:?}"
    );
    task.clean_up();
}

/// A tool folder's answer to a question that proposed a split is still read
/// for the split: with nothing to read it, the proposal stays open and the
/// task stays blocked, where taking it as a rejection would lose the split.
#[tokio::test]
async fn a_server_worded_answer_leaves_an_open_split_open() {
    let task = in_to_do("route-split", TWO, &["Architect"]).await;
    task.ask(task.tester).await;
    let question = task.issue().await.pinned_comment_id.expect("a pin");
    let workspace = task.issue().await.workspace_id;
    sqlx::query("insert into split_proposals (id, workspace_id, issue_id, comment_id, reason, entries, created_at) values (?,?,?,?, 'The parts ship apart.', '[]', ?)")
        .bind(Uuid::now_v7()).bind(workspace).bind(task.issue).bind(question).bind(task.now)
        .execute(&task.engine.db.pool).await.unwrap();
    task.engine
        .resume_worded_by_server(task.issue, "`/opt/go`: approved", None)
        .await
        .unwrap();

    let state: String = sqlx::query_scalar("select state from split_proposals where issue_id = ?")
        .bind(task.issue)
        .fetch_one(&task.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(state, "open");
    assert_eq!(task.issue().await.status, "blocked");
    assert_eq!(task.live_agent().await, None);
    task.clean_up();
}

/// A held task starts nobody, whoever judged its head: the named agent is not
/// passed over and nothing says the asker continues.
#[tokio::test]
async fn a_named_judge_on_a_held_task_is_not_passed_over() {
    let task = in_to_do("route-held", TWO, &[]).await;
    let (earlier, workspace) = (Uuid::now_v7(), task.issue().await.workspace_id);
    let project = task.issue().await.project_id;
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?, 'EX-6',6,'Schema','todo',?,?)")
        .bind(earlier).bind(workspace).bind(project).bind(task.repo).bind(task.now).bind(task.now)
        .execute(&task.engine.db.pool).await.unwrap();
    sqlx::query(
        "insert into issue_links (issue_id, linked_id, kind, created_at) values (?,?, 'after', ?)",
    )
    .bind(task.issue)
    .bind(earlier)
    .bind(task.now)
    .execute(&task.engine.db.pool)
    .await
    .unwrap();
    task.judge_head(task.tester).await;
    task.ask(task.architect).await;
    task.answer("@Test Author check the new case.").await;

    assert_eq!(task.live_agent().await, None);
    let notes = task.notes().await;
    assert!(
        !notes.iter().any(|note| note.contains("already judged")),
        "{notes:?}"
    );
    assert!(
        !task
            .issue()
            .await
            .turn_served
            .contains(&task.tester.to_string()),
        "the Test Author still owes its turn"
    );
    task.clean_up();
}
