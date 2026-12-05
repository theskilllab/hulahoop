//! A run in a repository is always given that repository's onboarding note.

use super::build_run_spec;
use crate::db::Db;
use crate::engine::Engine;
use crate::model::Run;
use chrono::{Duration, Utc};
use serde_json::Value;
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const HOW_TO_WORK: &str = "Run `just test`.\nOne test: `cargo test -p server name`.";

struct World {
    dir: PathBuf,
    engine: Engine,
    workspace: Uuid,
    agent: Uuid,
    project: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn world() -> World {
    let dir = env::temp_dir().join(format!("hulahoop-onboarding-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, agent) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Two',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','opencode-go/model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    World {
        dir,
        engine,
        workspace,
        agent,
        project,
    }
}

impl World {
    async fn repo(&self, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,?,'/tmp/repo','1',?)")
            .bind(id).bind(self.project).bind(name).bind(Utc::now()).execute(&self.engine.db.pool).await.unwrap();
        id
    }

    /// The claim spec of a fresh run on a fresh task in `repo`, or on a task
    /// with no project and no repository.
    async fn spec(&self, repo: Option<Uuid>, number: i64) -> Value {
        let (issue, run_id) = (Uuid::now_v7(), Uuid::now_v7());
        let now = Utc::now() - Duration::seconds(2);
        let project = repo.map(|_| self.project);
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(self.workspace).bind(project).bind(repo)
            .bind(format!("TWO-{number}")).bind(number).bind(now).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        let artifacts = self.dir.join(format!("artifacts-{number}"));
        fs::create_dir_all(&artifacts).unwrap();
        let bookmark = if repo.is_some() { "main" } else { "" };
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,?,'prompt',?,'running','opencode-go/model-x',?)")
            .bind(run_id).bind(issue).bind(repo).bind(self.agent).bind(bookmark)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(&self.engine.db.pool).await.unwrap();
        let run: Run = sqlx::query_as("select * from runs where id = ?")
            .bind(run_id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
        build_run_spec(&self.engine, &run).await.unwrap()
    }

    async fn onboarding(&self, repo: Uuid) {
        let now = Utc::now().to_rfc3339();
        sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, author, created_at, updated_at) values (?,?,'repository',?,'onboarding','Working in alpha',?,'builder',?,?)")
            .bind(Uuid::now_v7()).bind(self.workspace).bind(repo.to_string()).bind(HOW_TO_WORK)
            .bind(&now).bind(&now).execute(&self.engine.db.pool).await.unwrap();
    }
}

fn memory_files(spec: &Value) -> Vec<String> {
    spec["memories"]
        .as_array()
        .unwrap_or_else(|| panic!("the spec carries memories: {spec}"))
        .iter()
        .map(|note| note["file"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_run_in_a_repository_is_given_its_onboarding_note() {
    let w = world().await;
    let (a, b) = (w.repo("alpha").await, w.repo("beta").await);
    w.onboarding(a).await;

    let spec = w.spec(Some(a), 1).await;
    assert_eq!(memory_files(&spec)[0], "onboarding.md");
    assert!(spec["memories"][0]["body"]
        .as_str()
        .unwrap()
        .contains(HOW_TO_WORK));
    let prompt = spec["prompt"].as_str().unwrap();
    let heading = prompt
        .find("# How to work in this repository")
        .unwrap_or_else(|| panic!("no onboarding section: {prompt}"));
    assert!(prompt[heading..].contains(HOW_TO_WORK));
    let input: Value =
        serde_json::from_str(&fs::read_to_string(spec["input_path"].as_str().unwrap()).unwrap())
            .unwrap();
    assert!(input["memories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|note| note["file"] == "onboarding.md"));

    for (spec, which) in [
        (w.spec(Some(b), 2).await, "beta"),
        (w.spec(None, 3).await, "none"),
    ] {
        assert!(
            !memory_files(&spec).contains(&"onboarding.md".to_string()),
            "{which}"
        );
        let prompt = spec["prompt"].as_str().unwrap();
        assert!(
            !prompt.contains("# How to work in this repository"),
            "{which}"
        );
        assert!(!prompt.contains(HOW_TO_WORK), "{which}");
    }
}
