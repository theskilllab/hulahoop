//! A repository's first fetch files its onboarding task, one agent's run on
//! it records how the repository is set up, and no other task starts a run in
//! the repository until that is done.

use super::{record_turn_result, Engine, RunCompletion};
use crate::db::Db;
use crate::services::repos::onboarding::Found;
use crate::services::{IssueService, RepoService, RunnerJobService};
use chrono::{Duration, Utc};
use hulahoop_core::{AuthorType, IssueEvent};
use serde_json::json;
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// In progress names the Developer alone, so a run by anyone else on the
/// onboarding task was not the workflow document's choice.
const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// Which agents the workspace has.
#[derive(PartialEq)]
pub(super) enum Agents {
    /// The Developer ran recently and the Reviewer never did, so the
    /// Reviewer is the least recently run.
    Both,
    /// As `Both`, and an Outsider that never ran either and that no
    /// workflow names; by name it would come before the Reviewer.
    WithOutsider,
    /// The Reviewer alone, whom the workflow does not name.
    ReviewerOnly,
    None,
}

/// A workspace with `agents`, and one project with the repository `api`,
/// added and never fetched.
pub(super) struct World {
    directory: PathBuf,
    pub(super) engine: Engine,
    workspace: Uuid,
    project: Uuid,
    pub(super) repo: Uuid,
    pub(super) developer: Uuid,
    reviewer: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub(super) async fn world(tag: &str, agents: Agents) -> World {
    let directory = env::temp_dir().join(format!("hulahoop-onboard-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let then = Utc::now() - Duration::seconds(60);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,'Shop',?)")
        .bind(project)
        .bind(workspace)
        .bind(then)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'api','/srv/api','1',?)")
        .bind(repo).bind(project).bind(then).execute(&db.pool).await.unwrap();
    let outsider = Uuid::now_v7();
    let roster: &[(Uuid, &str)] = match agents {
        Agents::Both => &[(developer, "Developer"), (reviewer, "Reviewer")],
        Agents::WithOutsider => &[
            (developer, "Developer"),
            (reviewer, "Reviewer"),
            (outsider, "Outsider"),
        ],
        Agents::ReviewerOnly => &[(reviewer, "Reviewer")],
        Agents::None => &[],
    };
    for (id, name) in roster {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(then).bind(then)
                .execute(&db.pool).await.unwrap();
    }
    if matches!(agents, Agents::Both | Agents::WithOutsider) {
        // The Developer's earlier run, on a task with no repository.
        let (old, run) = (Uuid::now_v7(), Uuid::now_v7());
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'OLD-1',1,'Old','done',?,?)")
            .bind(old).bind(workspace).bind(then).bind(then).execute(&db.pool).await.unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt','/tmp','succeeded','model-x',?)")
            .bind(run).bind(old).bind(developer).bind(then).execute(&db.pool).await.unwrap();
    }
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    World {
        directory,
        engine,
        workspace,
        project,
        repo,
        developer,
        reviewer,
    }
}

impl World {
    /// The runner reports a finished fetch of the repository.
    async fn fetched(&self) {
        let job = RunnerJobService::new(&self.engine.db)
            .queue(self.repo, None, "fetch", json!({}))
            .await
            .unwrap();
        sqlx::query("update runner_jobs set status = 'running' where id = ?")
            .bind(job)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        self.engine
            .complete_job(
                job,
                json!({"base_revision": "abc123", "compared_with": "", "readme_line": null}),
                None,
            )
            .await
            .unwrap();
    }

    /// The tasks that onboard the repository.
    pub(super) async fn onboarding_tasks(&self) -> Vec<Uuid> {
        sqlx::query_scalar("select id from issues where onboards_repo_id = ? order by created_at")
            .bind(self.repo)
            .fetch_all(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// The one onboarding task, which has to exist.
    async fn onboarding(&self) -> Uuid {
        let tasks = self.onboarding_tasks().await;
        assert_eq!(tasks.len(), 1, "one onboarding task: {tasks:?}");
        tasks[0]
    }

    /// The live run on a task: its id and agent.
    pub(super) async fn live(&self, issue: Uuid) -> Option<(Uuid, Uuid)> {
        sqlx::query_as(
            "select id, agent_id from runs where issue_id = ? and status in ('queued', 'running')",
        )
        .bind(issue)
        .fetch_optional(&self.engine.db.pool)
        .await
        .unwrap()
    }

    /// An ordinary task in the repository, in progress; every agent has
    /// passed its probe there, so only the onboarding gate can hold it back.
    pub(super) async fn ordinary_task(&self, number: i64) -> Uuid {
        let issue = Uuid::now_v7();
        let now = Utc::now() - Duration::seconds(5);
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,'Feature','in_progress',?,?)")
            .bind(issue).bind(self.workspace).bind(self.project).bind(self.repo)
            .bind(format!("SHOP-{number}")).bind(number).bind(now).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        sqlx::query("insert or ignore into agent_preflight (agent_id, repo_id, ok, detail, checked_at) select id, ?, 1, 'ok', ? from agents")
            .bind(self.repo).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        issue
    }

    /// What `record_repository` leaves behind for `run`: the three values,
    /// each recorded as that run's.
    async fn recorded_by(&self, run: Uuid) {
        let pool = &self.engine.db.pool;
        sqlx::query("update repos set environment = 'host', setup_command = 'make setup', format_command = '', command_files = 'Makefile', commands_recorded_at = ? where id = ?")
            .bind(Utc::now().to_rfc3339()).bind(self.repo).execute(pool).await.unwrap();
        for field in ["environment", "setup", "format"] {
            sqlx::query("insert or replace into repo_recordings (repo_id, field, set_by, run_id, set_at) values (?,?, 'run', ?, ?)")
                .bind(self.repo).bind(field).bind(run).bind(Utc::now().to_rfc3339())
                .execute(pool).await.unwrap();
        }
    }

    /// What `save_note` leaves behind for the repository's onboarding note.
    async fn noted(&self) {
        let now = Utc::now().to_rfc3339();
        sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, author, created_at, updated_at) values (?,?,'repository',?,'onboarding','Working in api','Run `make test`. Format: none.','Reviewer',?,?)")
            .bind(Uuid::now_v7()).bind(self.workspace).bind(self.repo.to_string())
            .bind(&now).bind(&now).execute(&self.engine.db.pool).await.unwrap();
    }

    /// The run's turn ends with `done`, having published a commit.
    async fn done(&self, run: Uuid) {
        record_turn_result(&self.engine, run, Some("done"), None).await;
        let completion: RunCompletion = serde_json::from_value(json!({
            "status": "succeeded",
            "body": "Onboarded: host, `make setup`, no format.",
            "commit": "0123456789abcdef",
            "changed_paths": ["Cargo.lock"],
        }))
        .unwrap();
        self.engine.complete_run(run, completion).await.unwrap();
    }

    async fn status(&self, issue: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(issue)
            .await
            .unwrap()
            .status
    }

    /// The pinned comment of a task: its author type and body.
    async fn pinned(&self, issue: Uuid) -> Option<(String, String)> {
        let issue = IssueService::new(&self.engine.db).get(issue).await.unwrap();
        let id = issue.pinned_comment_id?;
        sqlx::query_as("select author_type, body from comments where id = ?")
            .bind(id)
            .fetch_optional(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn onboarded_at(&self) -> Option<String> {
        sqlx::query_scalar("select onboarded_at from repos where id = ?")
            .bind(self.repo)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    pub(super) async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }
}

/// A document whose first agent status says `any`, and that names the
/// Developer and the Reviewer later.
const ANY_FIRST: &str = "# Workflows\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: any\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// Done when 1 and 2: a repository's first fetch files one onboarding task,
/// in progress, and starts the agent the workflow names first, who needs no
/// probe first, though the Reviewer has waited longer and the workflow does
/// not name the Reviewer.
#[tokio::test]
async fn a_first_fetch_files_one_onboarding_task_and_starts_the_workflows_first_agent() {
    let w = world("first-fetch", Agents::Both).await;
    w.fetched().await;
    let task = w.onboarding().await;
    let issue = IssueService::new(&w.engine.db).get(task).await.unwrap();
    assert_eq!(issue.status, "in_progress");
    assert_eq!(issue.repo_id, Some(w.repo));
    assert_eq!(issue.project_id, Some(w.project));
    assert_eq!(issue.title, "Onboard repository `api`");
    assert!(issue.body.contains("Inbox"), "{}", issue.body);
    let (_, agent) = w.live(task).await.expect("a run on the onboarding task");
    assert_eq!(
        agent, w.developer,
        "the workflow's first agent, not the longest waiting"
    );
    assert_eq!(w.count("select count(*) from agent_preflight").await, 0);
    assert_eq!(
        w.count("select count(*) from runner_jobs where kind = 'preflight'")
            .await,
        0,
        "the onboarding run is not held back by a probe"
    );
    assert_eq!(w.onboarded_at().await, None);

    w.fetched().await;
    assert_eq!(
        w.onboarding_tasks().await,
        [task],
        "a second fetch files nothing"
    );
}

/// No task but the onboarding one starts a run in the repository before it
/// is onboarded; the tasks that waited start when the onboarding is done.
#[tokio::test]
async fn a_task_in_the_repository_waits_for_its_onboarding() {
    let w = world("gate", Agents::Both).await;
    w.fetched().await;
    let task = w.onboarding().await;
    let feature = w.ordinary_task(2).await;
    let refused = w
        .engine
        .start_run(feature, Some(w.developer), None)
        .await
        .expect_err("the repository is being onboarded");
    let reason = refused.to_string();
    assert!(reason.contains("being onboarded"), "{reason}");
    assert!(reason.contains("`api`"), "{reason}");
    assert_eq!(w.live(feature).await, None);

    let (run, _) = w.live(task).await.unwrap();
    w.recorded_by(run).await;
    w.noted().await;
    w.done(run).await;
    let (_, agent) = w.live(feature).await.expect("the waiting task started");
    assert_eq!(agent, w.developer);
}

/// Done when 1, the engine's half: `done` after the recording and the note
/// onboards the repository, closes the task, counts as the agent's passed
/// probe there, and publishes nothing.
#[tokio::test]
async fn done_with_the_recording_and_the_note_onboards_the_repository() {
    let w = world("done", Agents::Both).await;
    w.fetched().await;
    let task = w.onboarding().await;
    let (run, agent) = w.live(task).await.unwrap();
    w.recorded_by(run).await;
    w.noted().await;
    w.done(run).await;

    assert!(w.onboarded_at().await.is_some());
    assert_eq!(w.status(task).await, "done");
    let probe: (i64,) =
        sqlx::query_as("select ok from agent_preflight where agent_id = ? and repo_id = ?")
            .bind(agent)
            .bind(w.repo)
            .fetch_one(&w.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(probe, (1,));
    let head: Option<String> = sqlx::query_scalar("select head_bookmark from runs where id = ?")
        .bind(run)
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(head, None, "an onboarding run publishes no head");
    let issue = IssueService::new(&w.engine.db).get(task).await.unwrap();
    assert_eq!(issue.current_run_id, None);
    assert_eq!(issue.pr_number, None);
}

/// `done` is not taken on the agent's word: without the recording, or
/// without the onboarding note, the task stops for a person and the
/// repository stays gated.
#[tokio::test]
async fn done_without_the_recording_or_the_note_blocks_the_task() {
    for missing in ["record_repository", "onboarding note"] {
        let w = world("unproven", Agents::Both).await;
        w.fetched().await;
        let task = w.onboarding().await;
        let (run, _) = w.live(task).await.unwrap();
        if missing == "record_repository" {
            w.noted().await;
        } else {
            w.recorded_by(run).await;
        }
        w.done(run).await;
        assert_eq!(w.status(task).await, "blocked", "{missing}");
        let (author, body) = w.pinned(task).await.expect("a pinned note");
        assert_eq!(author, "server", "{missing}");
        assert!(body.contains(missing), "{missing}: {body}");
        assert_eq!(w.onboarded_at().await, None, "{missing}");
    }
}

/// A recording by a run of another task does not prove this task's work.
#[tokio::test]
async fn a_recording_by_another_tasks_run_is_not_proof() {
    let w = world("other-run", Agents::Both).await;
    w.fetched().await;
    let task = w.onboarding().await;
    let (run, _) = w.live(task).await.unwrap();
    let old: Uuid = sqlx::query_scalar("select id from runs where agent_id = ?")
        .bind(w.developer)
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();
    w.recorded_by(old).await;
    w.noted().await;
    w.done(run).await;
    assert_eq!(w.status(task).await, "blocked");
    assert_eq!(w.onboarded_at().await, None);
}

/// Done when 5: a question blocks the onboarding task where the Inbox shows
/// it, nothing else starts in the repository, and the answer starts the agent
/// that asked, though the workflow by then names another first.
#[tokio::test]
async fn a_question_blocks_onboarding_and_the_answer_resumes_the_same_agent() {
    let w = world("question", Agents::Both).await;
    w.fetched().await;
    let task = w.onboarding().await;
    let feature = w.ordinary_task(2).await;
    let (run, agent) = w.live(task).await.unwrap();
    record_turn_result(
        &w.engine,
        run,
        None,
        Some("`make` is not installed; where is it?"),
    )
    .await;
    let asked: RunCompletion =
        serde_json::from_value(json!({"status": "succeeded", "body": "Need make."})).unwrap();
    w.engine.complete_run(run, asked).await.unwrap();

    assert_eq!(w.status(task).await, "blocked");
    let (author, body) = w.pinned(task).await.expect("the question is pinned");
    assert_eq!(author, "agent");
    assert!(body.contains("`make` is not installed"), "{body}");
    assert!(w
        .engine
        .start_run(feature, Some(w.reviewer), None)
        .await
        .is_err());
    assert_eq!(w.live(feature).await, None);
    assert_eq!(agent, w.developer, "the workflow's first agent asked");
    w.engine
        .set_workflow(w.workspace, &DOC.replace("@Developer", "@Reviewer"))
        .await
        .unwrap();

    let answered = w
        .engine
        .resume_issue(task, "It is in /opt/make/bin.")
        .await
        .unwrap();
    assert_eq!(answered.status, "in_progress");
    let (next, again) = w.live(task).await.expect("the answer starts a run");
    assert_ne!(next, run);
    assert_eq!(again, agent);
    assert_eq!(w.live(feature).await, None, "still waiting for onboarding");
}

/// With no agent in the workspace, the task is filed and stops for a person
/// with a note saying why.
#[tokio::test]
async fn with_no_agent_the_onboarding_task_is_blocked_with_a_note() {
    let w = world("no-agent", Agents::None).await;
    w.fetched().await;
    let task = w.onboarding().await;
    assert_eq!(w.status(task).await, "blocked");
    assert_eq!(w.live(task).await, None);
    let (author, body) = w.pinned(task).await.expect("a pinned note");
    assert_eq!(author, "server");
    assert!(body.contains("No agent can onboard `api`"), "{body}");
}

/// Done when 5: a project with no repository is never asked anything, and
/// its task starts as before.
#[tokio::test]
async fn a_project_with_no_repository_gets_no_onboarding() {
    let w = world("repo-less", Agents::Both).await;
    let (project, issue) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,'Notes',?)")
        .bind(project)
        .bind(w.workspace)
        .bind(now)
        .execute(&w.engine.db.pool)
        .await
        .unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,null,'NOTE-1',1,'Write it','in_progress',?,?)")
        .bind(issue).bind(w.workspace).bind(project).bind(now).bind(now)
        .execute(&w.engine.db.pool).await.unwrap();

    w.engine
        .start_run(issue, Some(w.developer), None)
        .await
        .expect("a repository-less task starts as before");
    assert_eq!(
        w.count("select count(*) from issues where onboards_repo_id is not null")
            .await,
        0
    );
    assert_eq!(
        w.count("select count(*) from comments where pinned = 1")
            .await,
        0,
        "nobody is asked anything"
    );
}

/// The borrowed agent is said once, in a server comment linked to the run,
/// not pinned: a pinned server comment is how a blocked reason is known.
#[tokio::test]
async fn the_first_run_says_whose_model_it_borrows() {
    let w = world("borrow", Agents::Both).await;
    w.fetched().await;
    let task = w.onboarding().await;
    let (run, _) = w.live(task).await.unwrap();
    let said: Vec<(String, bool, Option<Uuid>, String)> = sqlx::query_as(
        "select author_type, pinned, run_id, body from comments where issue_id = ? and author_type = 'server'",
    )
    .bind(task)
    .fetch_all(&w.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(said.len(), 1, "one server comment: {said:?}");
    let (_, pinned, linked, body) = &said[0];
    assert!(!pinned, "{body}");
    assert_eq!(*linked, Some(run), "{body}");
    assert!(body.contains("Developer"), "{body}");
    assert!(body.contains("model-x"), "{body}");
    assert_eq!(w.pinned(task).await, None);
    assert_eq!(w.status(task).await, "in_progress");
}

/// Done when 2, with `any`: the longest waiting of the agents the workflow
/// names, never an agent it does not name, though that one waited as long.
#[tokio::test]
async fn any_first_picks_the_longest_waiting_named_agent() {
    let w = world("any", Agents::WithOutsider).await;
    w.engine.set_workflow(w.workspace, ANY_FIRST).await.unwrap();
    w.fetched().await;
    let task = w.onboarding().await;
    let (_, agent) = w.live(task).await.expect("a run on the onboarding task");
    assert_eq!(agent, w.reviewer);
}

/// `any` with names of which none exists stops for a person.
#[tokio::test]
async fn any_first_with_no_named_agent_in_the_workspace_is_blocked() {
    let w = world("any-ghost", Agents::Both).await;
    let doc = ANY_FIRST.replace("@Developer, @Reviewer", "@Ghost");
    w.engine.set_workflow(w.workspace, &doc).await.unwrap();
    w.fetched().await;
    let task = w.onboarding().await;
    assert_eq!(w.status(task).await, "blocked");
    assert_eq!(w.live(task).await, None);
    let (author, body) = w.pinned(task).await.expect("a pinned note");
    assert_eq!(author, "server");
    assert!(body.contains("No agent can onboard `api`"), "{body}");
    assert!(
        body.contains("none of the agents it names exists"),
        "{body}"
    );
}

/// Done when 4: a workflow that names no agent stops the task for a person,
/// though the workspace has agents.
#[tokio::test]
async fn a_workflow_naming_no_agent_blocks_onboarding_with_a_note() {
    let w = world("nobody-named", Agents::Both).await;
    let doc = DOC.replace("@Developer", "human");
    w.engine.set_workflow(w.workspace, &doc).await.unwrap();
    w.fetched().await;
    let task = w.onboarding().await;
    assert_eq!(w.status(task).await, "blocked");
    assert_eq!(w.live(task).await, None);
    let (author, body) = w.pinned(task).await.expect("a pinned note");
    assert_eq!(author, "server");
    assert!(body.contains("No agent can onboard `api`"), "{body}");
    assert!(body.contains("the workflow names no agent"), "{body}");
}

/// A name nobody answers to stops the task; another agent is not picked.
#[tokio::test]
async fn a_named_agent_that_does_not_exist_blocks_onboarding_with_a_note() {
    let w = world("missing-name", Agents::ReviewerOnly).await;
    w.fetched().await;
    let task = w.onboarding().await;
    assert_eq!(w.status(task).await, "blocked");
    assert_eq!(w.live(task).await, None);
    let (author, body) = w.pinned(task).await.expect("a pinned note");
    assert_eq!(author, "server");
    assert!(body.contains("No agent can onboard `api`"), "{body}");
    assert!(body.contains("answers to that name"), "{body}");
}

/// Done when 5: a wrong command is corrected by commenting on the Done
/// onboarding task and reopening it. The agent that onboarded the repository
/// runs again, its new recording replaces the first, the task goes back to
/// Done, and the repository's other tasks are never held meanwhile.
#[tokio::test]
async fn a_done_onboarding_task_reopened_runs_the_same_agent_and_its_recording_replaces_the_first()
{
    let w = world("reopen", Agents::Both).await;
    w.fetched().await;
    let task = w.onboarding().await;
    let (first, agent) = w.live(task).await.unwrap();
    w.recorded_by(first).await;
    w.noted().await;
    w.done(first).await;
    assert_eq!(w.status(task).await, "done");
    let onboarded = w.onboarded_at().await.expect("onboarded");

    w.engine
        .comment(
            task,
            AuthorType::Human,
            None,
            "The setup command is `make deps`, not `make setup`.",
            false,
        )
        .await
        .unwrap();
    w.engine.transition(task, IssueEvent::Reopen).await.unwrap();

    let (again, who) = w.live(task).await.expect("reopening starts a run");
    assert_ne!(again, first);
    assert_eq!(who, agent, "the agent that onboarded it runs again");
    let feature = w.ordinary_task(2).await;
    w.engine
        .start_run(feature, Some(w.reviewer), None)
        .await
        .expect("an ordinary task starts while onboarding runs again");

    let found = Found {
        environment: "host".to_string(),
        setup: "make deps".to_string(),
        format: String::new(),
        files: vec!["Makefile".to_string()],
    };
    let kept = RepoService::new(&w.engine.db)
        .record_found(w.repo, &found, again)
        .await
        .unwrap();
    assert!(kept.is_empty(), "nothing a person set: {kept:?}");
    w.done(again).await;

    let repo = RepoService::new(&w.engine.db).get(w.repo).await.unwrap();
    assert_eq!(repo.setup_command, "make deps");
    assert_eq!(w.status(task).await, "done");
    assert_eq!(w.onboarded_at().await, Some(onboarded));
}
