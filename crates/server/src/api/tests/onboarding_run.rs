//! The run of a repository's onboarding task: sent no commands to run, and
//! told how to onboard the repository.

use super::build_run_spec;
use crate::db::Db;
use crate::engine::Engine;
use crate::model::Run;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// The fixture agent's own instructions, in a frame onboarding must not take.
const OWN_INSTRUCTIONS: &str = "Review the diff you are given and look no further.";

struct World {
    directory: PathBuf,
    engine: Engine,
    workspace: Uuid,
    project: Uuid,
    repo: Uuid,
    agent: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// One repository, `api`, whose owner set the setup to `make deps` and whose
/// last run recorded `host` and the format `make fmt`.
async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-onboarding-run-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent, owner) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Shop',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, environment, setup_command, format_command, commands_recorded_at, created_at) values (?,?, 'api','/tmp/repo','1','host','make deps','make fmt',?,?)")
        .bind(repo).bind(project).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into users (id, name, email, created_at) values (?, 'Reza', null, ?)")
        .bind(owner)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    for (field, set_by, user) in [
        ("environment", "run", None),
        ("setup", "person", Some(owner)),
        ("format", "run", None),
    ] {
        sqlx::query("insert into repo_recordings (repo_id, field, set_by, user_id, set_at) values (?,?,?,?,?)")
            .bind(repo).bind(field).bind(set_by).bind(user).bind(now)
            .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, agents_md, created_at, updated_at) values (?,?, 'builder','fake','fake',?,?,?)")
        .bind(agent).bind(workspace).bind(OWN_INSTRUCTIONS).bind(now).bind(now).execute(&db.pool).await.unwrap();
    World {
        directory,
        engine: Engine::new(db),
        workspace,
        project,
        repo,
        agent,
    }
}

impl World {
    /// The spec of a running run on a new task in the repository; the task
    /// onboards it when `onboards` is set.
    async fn spec(&self, number: i64, onboards: bool) -> Value {
        let (issue, run) = (Uuid::now_v7(), Uuid::now_v7());
        let now = Utc::now() - Duration::seconds(2);
        let title = if onboards {
            "Onboard repository `api`"
        } else {
            "Add a page"
        };
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,?,'in_progress',?,?)")
            .bind(issue).bind(self.workspace).bind(self.project).bind(self.repo)
            .bind(format!("SHOP-{number}")).bind(number).bind(title).bind(now).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        if onboards {
            sqlx::query("update issues set onboards_repo_id = ? where id = ?")
                .bind(self.repo)
                .bind(issue)
                .execute(&self.engine.db.pool)
                .await
                .unwrap();
        }
        let artifacts = self.directory.join(run.to_string());
        fs::create_dir_all(&artifacts).unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt',?,'running','fake',?)")
            .bind(run).bind(issue).bind(self.repo).bind(self.agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        let run: Run = sqlx::query_as("select * from runs where id = ?")
            .bind(run)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
        build_run_spec(&self.engine, &run).await.unwrap()
    }
}

fn prompt(spec: &Value) -> &str {
    spec["prompt"]
        .as_str()
        .unwrap_or_else(|| panic!("the spec carries a prompt: {spec}"))
}

/// A recorded setup that broke must not stop the run that repairs it: the
/// onboarding run tries the commands itself, and the runner runs none.
#[tokio::test]
async fn an_onboarding_run_is_sent_no_commands() {
    let w = world().await;
    assert_eq!(
        w.spec(1, true).await["repository"],
        json!({ "environment": "host", "setup_command": "", "format_command": "" })
    );
    assert_eq!(
        w.spec(2, false).await["repository"],
        json!({ "environment": "host", "setup_command": "make deps", "format_command": "make fmt" }),
        "any other run is sent what is recorded"
    );
}

/// Done when 3: the onboarding prompt says a skill that names the commands
/// wins over what the agent works out, and tells the agent how to record
/// what it found.
#[tokio::test]
async fn the_onboarding_prompt_says_a_skill_wins_and_how_to_record() {
    let w = world().await;
    let spec = w.spec(1, true).await;
    let prompt = prompt(&spec);
    for line in [
        "A skill that names the setup or format command wins",
        "record_repository",
        "save_note",
        "onboarding",
        "ask_question",
        "name_commit",
        "README",
        "Makefile",
    ] {
        assert!(prompt.contains(line), "the prompt names {line}: {prompt}");
    }
    let recorded = prompt
        .lines()
        .find(|line| line.starts_with("Recorded now:"))
        .unwrap_or_else(|| panic!("a `Recorded now:` line: {prompt}"));
    assert!(recorded.contains("environment host"), "{recorded}");
    assert!(
        recorded.contains("setup `make deps` (set by a person: kept)"),
        "{recorded}"
    );
    assert!(recorded.contains("format `make fmt`"), "{recorded}");
    assert!(
        !prompt.contains("choose_repository"),
        "a one-repository task chooses nothing: {prompt}"
    );
}

/// Only the onboarding task's run is told to onboard.
#[tokio::test]
async fn an_ordinary_runs_prompt_has_no_onboarding_section() {
    let w = world().await;
    let spec = w.spec(1, false).await;
    let prompt = prompt(&spec);
    assert!(!prompt.contains("record_repository"), "{prompt}");
    assert!(!prompt.contains("Recorded now:"), "{prompt}");
}

/// Done when 3: an onboarding run borrows the agent's harness and model but
/// carries the onboarding instructions only, not the agent's own.
#[tokio::test]
async fn an_onboarding_runs_prompt_leaves_out_the_agents_own_instructions() {
    let w = world().await;
    let spec = w.spec(1, true).await;
    let prompt = prompt(&spec);
    assert!(!prompt.contains(OWN_INSTRUCTIONS), "{prompt}");
    assert!(!prompt.contains("# How you work"), "{prompt}");
    assert!(prompt.contains("record_repository"), "{prompt}");
}

/// The same agent's ordinary run still carries its own instructions.
#[tokio::test]
async fn an_ordinary_runs_prompt_keeps_the_agents_own_instructions() {
    let w = world().await;
    let spec = w.spec(1, false).await;
    let prompt = prompt(&spec);
    assert!(prompt.contains("# How you work"), "{prompt}");
    assert!(prompt.contains(OWN_INSTRUCTIONS), "{prompt}");
}
