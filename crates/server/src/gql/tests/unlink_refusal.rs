//! The server says why a repository cannot be unlinked before anyone tries,
//! in the same words the unlink would fail with.

use super::build_schema;
use super::repo_less::as_owner;
use crate::db::Db;
use crate::engine::Engine;
use chrono::Utc;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const ONE_TASK: &str = "1 open task still uses this repository. Finish or move them first.";
const TWO_TASKS: &str = "2 open tasks still use this repository. Finish or move them first.";
const HISTORY: &str = "This repository has run history, which unlinking would delete.";

/// A workspace with one project and one repository with no tasks or runs.
struct World {
    directory: PathBuf,
    engine: Arc<Engine>,
    workspace: Uuid,
    project: Uuid,
    repo: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-unlink-refusal-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'App',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, onboarded_at, created_at) values (?,?, 'repo','/srv/repo','1',?,?)")
        .bind(repo).bind(project).bind(now).bind(now).execute(&db.pool).await.unwrap();
    World {
        directory,
        engine: Arc::new(Engine::new(db)),
        workspace,
        project,
        repo,
    }
}

impl World {
    /// A task in the repository with `status`.
    async fn task(&self, number: i64, status: &str) -> Uuid {
        let issue = Uuid::now_v7();
        let now = Utc::now();
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,'Work',?,?,?)")
            .bind(issue).bind(self.workspace).bind(self.project).bind(self.repo)
            .bind(format!("APP-{number}")).bind(number).bind(status).bind(now).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        issue
    }

    /// A finished run in the repository, on a finished task.
    async fn run(&self) {
        let issue = self.task(90, "done").await;
        let agent = Uuid::now_v7();
        let now = Utc::now();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
            .bind(agent).bind(self.workspace).bind(now).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'','prompt','/tmp','succeeded','model-x',?)")
            .bind(Uuid::now_v7()).bind(issue).bind(self.repo).bind(agent).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
    }

    /// The repository's `unlinkRefusal`, as the projects screen asks for it.
    async fn refusal(&self) -> Value {
        let schema = build_schema(self.engine.clone());
        let owner = self.engine.db.local_user_id().await.unwrap();
        let workspace = self.workspace;
        let response = schema
            .execute(as_owner(
                owner,
                format!(r#"{{ projects(workspaceId: "{workspace}") {{ repos {{ id unlinkRefusal }} }} }}"#),
            ))
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().unwrap();
        data["projects"][0]["repos"][0]["unlinkRefusal"].clone()
    }

    /// What `unlinkRepo` answers: the error message, or `None` when it unlinked.
    async fn unlink(&self) -> Option<String> {
        let schema = build_schema(self.engine.clone());
        let owner = self.engine.db.local_user_id().await.unwrap();
        let repo = self.repo;
        let response = schema
            .execute(as_owner(
                owner,
                format!(r#"mutation {{ unlinkRepo(id: "{repo}") {{ id }} }}"#),
            ))
            .await;
        response.errors.first().map(|error| error.message.clone())
    }
}

/// Done when 6: a repository with neither open tasks nor runs has no reason.
#[tokio::test]
async fn a_repository_with_no_tasks_or_runs_has_no_refusal() {
    let w = world().await;
    assert_eq!(w.refusal().await, Value::Null);
    assert_eq!(w.unlink().await, None, "and the unlink goes through");
}

/// Finished tasks without runs do not stop the unlink.
#[tokio::test]
async fn a_finished_task_alone_gives_no_refusal() {
    let w = world().await;
    w.task(1, "done").await;
    w.task(2, "cancelled").await;
    assert_eq!(w.refusal().await, Value::Null);
}

/// Done when 6: one open task, in the words `unlinkRepo` refuses with.
#[tokio::test]
async fn one_open_task_is_the_singular_sentence_and_the_unlink_says_the_same() {
    let w = world().await;
    w.task(1, "in_progress").await;
    assert_eq!(w.refusal().await, ONE_TASK);
    assert_eq!(w.unlink().await.as_deref(), Some(ONE_TASK));
}

#[tokio::test]
async fn two_open_tasks_are_the_plural_sentence_and_the_unlink_says_the_same() {
    let w = world().await;
    w.task(1, "todo").await;
    w.task(2, "blocked").await;
    assert_eq!(w.refusal().await, TWO_TASKS);
    assert_eq!(w.unlink().await.as_deref(), Some(TWO_TASKS));
}

/// Done when 6: a run and no open task is the run history sentence.
#[tokio::test]
async fn a_run_is_run_history_and_the_unlink_says_the_same() {
    let w = world().await;
    w.run().await;
    assert_eq!(w.refusal().await, HISTORY);
    assert_eq!(w.unlink().await.as_deref(), Some(HISTORY));
}

/// Open tasks are reported before run history, as `unlinkRepo` does.
#[tokio::test]
async fn open_tasks_come_before_run_history() {
    let w = world().await;
    w.run().await;
    w.task(1, "in_progress").await;
    assert_eq!(w.refusal().await, ONE_TASK);
    assert_eq!(w.unlink().await.as_deref(), Some(ONE_TASK));
}
