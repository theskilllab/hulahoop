//! An agent whose turn cannot go on returns the task to an earlier agent of
//! the same status: that agent runs with the reason, then the returner runs
//! again. The same pair returns once per stay; the second time a person
//! decides.

use super::{Engine, RunCompletion};
use crate::api::returned;
use crate::db::Db;
use crate::model::{Comment, Issue, Run};
use crate::services::{CommentService, IssueService, RunService};
use chrono::{DateTime, Duration, Utc};
use hulahoop_core::{AuthorType, IssueStatus};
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

const REASON: &str = "The plan leaves out archived rows; EX-7's tests need it.";

/// A task in To do with three agents in the workspace. The Architect has
/// had its turn.
struct Task {
    directory: PathBuf,
    engine: Engine,
    issue: Uuid,
    architect: Uuid,
    tester: Uuid,
    developer: Uuid,
}

async fn in_to_do(tag: &str, to_do: &str) -> Task {
    let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, issue) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (architect, tester, developer) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now: DateTime<Utc> = Utc::now() - Duration::seconds(30);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Return',?)",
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
    let queue: Vec<&str> = to_do
        .split(", ")
        .map(|name| name.trim_start_matches('@'))
        .collect();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'EX-7',7,'Export','todo',?,?,1,?,?)")
        .bind(issue).bind(workspace).bind(project).bind(repo)
        .bind(serde_json::json!(queue).to_string())
        .bind(serde_json::json!([architect.to_string()]).to_string())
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
        architect,
        tester,
        developer,
    }
}

fn succeeded(body: &str) -> RunCompletion {
    serde_json::from_value(serde_json::json!({ "status": "succeeded", "body": body })).unwrap()
}

impl Task {
    /// A run of `agent` on the task, started as the engine starts one.
    async fn start(&self, agent: Uuid) -> Run {
        self.engine
            .start_run(self.issue, Some(agent), None)
            .await
            .unwrap()
    }

    /// A run of `agent`, written directly so that several can exist at once
    /// for the refusals. It is not live: a task has one live run at a time.
    async fn running(&self, agent: Uuid) -> Run {
        let (id, repo) = (Uuid::now_v7(), self.issue().await.repo_id);
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
            .bind(id).bind(self.issue).bind(repo).bind(agent).bind(Utc::now())
            .execute(&self.engine.db.pool).await.unwrap();
        RunService::new(&self.engine.db).get(id).await.unwrap()
    }

    /// `run` records a return to `to`, through the call the tool makes.
    async fn record_return(&self, run: &Run, to: &str) -> anyhow::Result<()> {
        let issue = self.issue().await;
        self.engine
            .record_return(run, &issue, to, REASON)
            .await
            .map(|_| ())
    }

    /// The live run, which must be `agent`'s, returns the task to the
    /// Architect and its turn ends.
    async fn return_live(&self, agent: Uuid) -> Run {
        let run = self.live_run().await.expect("a live run");
        assert_eq!(run.agent_id, agent);
        self.record_return(&run, "Architect").await.unwrap();
        self.engine
            .complete_run(run.id, succeeded("Returned to the Architect."))
            .await
            .unwrap();
        run
    }

    /// The live run ends `done`.
    async fn finish_done(&self) {
        let run = self.live_run().await.expect("a live run");
        super::record_turn_result(&self.engine, run.id, Some("done"), None).await;
        self.engine
            .complete_run(run.id, succeeded("Done."))
            .await
            .unwrap();
    }

    async fn issue(&self) -> Issue {
        IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap()
    }

    async fn live_run(&self) -> Option<Run> {
        RunService::new(&self.engine.db)
            .live_on(self.issue)
            .await
            .unwrap()
    }

    async fn live_agent(&self) -> Option<Uuid> {
        self.live_run().await.map(|run| run.agent_id)
    }

    async fn thread(&self) -> Vec<Comment> {
        CommentService::new(&self.engine.db)
            .thread(self.issue, false)
            .await
            .unwrap()
    }

    async fn bodies(&self, author: AuthorType) -> Vec<String> {
        self.thread()
            .await
            .into_iter()
            .filter(|comment| comment.author_type == author.as_str())
            .map(|comment| comment.body)
            .collect()
    }

    fn pair(&self) -> String {
        format!("{}>{}", self.tester, self.architect)
    }

    fn clean_up(self) {
        let _ = fs::remove_dir_all(self.directory);
    }
}

/// The Test Author returns the task to the Architect: the Architect runs
/// with the reason and who returned it, then the Test Author runs again and
/// is not told of the return.
#[tokio::test]
async fn a_returned_task_runs_the_earlier_agent_and_then_the_returner() {
    let task = in_to_do("return-back", TWO).await;
    task.start(task.tester).await;
    task.return_live(task.tester).await;

    assert!(
        task.bodies(AuthorType::Agent)
            .await
            .contains(&format!("Returned to Architect: {REASON}")),
        "{:?}",
        task.bodies(AuthorType::Agent).await
    );
    let architect_run = task.live_run().await.expect("the Architect runs");
    assert_eq!(architect_run.agent_id, task.architect);
    let handed = returned::run_returned(&task.engine, task.issue, &architect_run)
        .await
        .unwrap()
        .expect("the Architect is told of the return");
    assert_eq!(handed.reason, REASON);
    assert_eq!(handed.by, "Test Author");
    let issue = task.issue().await;
    assert_eq!(issue.status, "todo");
    assert!(
        issue.turn_returns.contains(&task.pair()),
        "{}",
        issue.turn_returns
    );

    task.finish_done().await;
    let tester_run = task.live_run().await.expect("the Test Author runs again");
    assert_eq!(tester_run.agent_id, task.tester);
    assert!(
        returned::run_returned(&task.engine, task.issue, &tester_run)
            .await
            .unwrap()
            .is_none()
    );
    task.clean_up();
}

/// Every refusal at the call, in D2's wording, and nothing is recorded.
#[tokio::test]
async fn a_return_to_a_later_agent_itself_or_another_status_is_refused() {
    let task = in_to_do("return-refused", THREE).await;
    let run = task.running(task.tester).await;
    let refusals = [
        (
            "Developer",
            "Developer does not come before you in To do. A task is returned only to an agent before you: Architect. To hand your own work on, call record_verdict.",
        ),
        (
            "@test author",
            "Test Author does not come before you in To do. A task is returned only to an agent before you: Architect. To hand your own work on, call record_verdict.",
        ),
        (
            "@Nobody",
            "Nobody has no turn in To do per WORKFLOWS.md. A task is returned only to an agent that comes before you in the same status: Architect.",
        ),
        (
            "human",
            "human has no turn in To do per WORKFLOWS.md. A task is returned only to an agent that comes before you in the same status: Architect.",
        ),
    ];
    for (to, wording) in refusals {
        let error = task.record_return(&run, to).await.unwrap_err();
        assert_eq!(error.to_string(), wording, "to {to}");
    }
    let first = task.running(task.architect).await;
    let error = task.record_return(&first, "Test Author").await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Test Author does not come before you in To do. A task is returned only to an agent before you: nobody comes before you. To hand your own work on, call record_verdict."
    );
    for run in [run.id, first.id] {
        assert!(RunService::new(&task.engine.db)
            .turn_result(run)
            .await
            .unwrap()
            .is_none());
    }
    task.clean_up();
}

/// An agent of another status, and a caller the status does not name.
#[tokio::test]
async fn a_return_outside_the_status_is_refused() {
    let task = in_to_do("return-outside", TWO).await;
    let run = task.running(task.tester).await;
    let error = task.record_return(&run, "Developer").await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Developer has no turn in To do per WORKFLOWS.md. A task is returned only to an agent that comes before you in the same status: Architect."
    );
    let outsider = task.running(task.developer).await;
    let error = task
        .record_return(&outsider, "Architect")
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Developer has no turn in To do per WORKFLOWS.md, so it cannot return the task. To ask a person, call ask_question."
    );
    for run in [run.id, outsider.id] {
        assert!(RunService::new(&task.engine.db)
            .turn_result(run)
            .await
            .unwrap()
            .is_none());
    }
    task.clean_up();
}

/// The same pair a second time in one stay goes to a person: the reason is
/// the Test Author's pinned question, the server says why, nothing starts.
/// An answer naming the Architect then starts it.
#[tokio::test]
async fn a_second_return_of_the_same_pair_goes_to_a_person() {
    let task = in_to_do("return-twice", TWO).await;
    task.start(task.tester).await;
    task.return_live(task.tester).await;
    task.finish_done().await;
    let second = task.return_live(task.tester).await;

    assert_eq!(task.live_run().await.map(|run| run.id), None);
    let issue = task.issue().await;
    assert_eq!(issue.status, "blocked");
    assert_eq!(
        issue.turn_returns,
        serde_json::json!([task.pair()]).to_string(),
        "no second pair"
    );
    let pinned = issue.pinned_comment_id.expect("a pinned question");
    let question = task
        .thread()
        .await
        .into_iter()
        .find(|comment| comment.id == pinned)
        .expect("the pinned comment");
    assert_eq!(question.author_type, AuthorType::Agent.as_str());
    assert_eq!(question.body, REASON);
    assert_eq!(question.run_id, Some(second.id));
    let notes = task.bodies(AuthorType::Server).await;
    assert!(
        notes.contains(&"Test Author returned this task to Architect a second time in To do. A task goes back to the same agent once; after that a person decides. Test Author's reason is the question below: name @Architect in your answer to give it the turn again, or tell Test Author how to go on.".to_string()),
        "{notes:?}"
    );

    task.engine
        .answer_as(task.issue, "@Architect please update the plan", None)
        .await
        .unwrap();
    assert_eq!(task.live_agent().await, Some(task.architect));
    task.clean_up();
}

/// A failed turn's return is not carried out: nobody starts on its account
/// and no `Returned to` comment is written.
#[tokio::test]
async fn a_failed_turns_return_is_not_carried_out() {
    let task = in_to_do("return-failed", TWO).await;
    let run = task.start(task.tester).await;
    task.record_return(&run, "Architect").await.unwrap();
    let failed: RunCompletion =
        serde_json::from_value(serde_json::json!({ "status": "failed", "error": "boom" })).unwrap();
    task.engine.complete_run(run.id, failed).await.unwrap();

    assert_ne!(task.live_agent().await, Some(task.architect));
    assert!(!task
        .bodies(AuthorType::Agent)
        .await
        .iter()
        .any(|body| body.starts_with("Returned to")));
    assert_eq!(task.issue().await.turn_returns, "[]");
    task.clean_up();
}

/// A move to another status starts a new stay: the pairs are forgotten.
#[tokio::test]
async fn a_move_to_another_status_clears_the_returns() {
    let task = in_to_do("return-move", TWO).await;
    task.start(task.tester).await;
    task.return_live(task.tester).await;
    assert_ne!(task.issue().await.turn_returns, "[]");

    task.engine
        .move_to(task.issue, IssueStatus::InProgress)
        .await
        .unwrap();
    assert_eq!(task.issue().await.turn_returns, "[]");
    task.clean_up();
}
