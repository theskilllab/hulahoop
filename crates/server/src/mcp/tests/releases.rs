//! `list_releases` and `preview_release`: a person names a repository of
//! their workspaces by id, a run reads its own task's repository or one of
//! its project's by name, and both get what `ReleaseService` derives.

use crate::db::{now_rfc3339, Db};
use crate::engine::Engine;
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use crate::model::Run;
use crate::services::projects::NewProject;
use crate::services::releases::{RecordedTag, ReleaseHistoryService};
use crate::services::repos::NewRepo;
use crate::services::{IssueService, ProjectService, RepoService};
use crate::tenancy::PROJECT_COLORS;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// A workspace with project `Bali`, its repository `app` recorded with the
/// line `c1..c8` and tags `v0.1.2` at c3 and `v0.1.3` at c6, and three Done
/// tasks merged at c2, c4 and c7.
struct World {
    engine: Engine,
    directory: PathBuf,
    workspace: Uuid,
    project: Uuid,
    repo: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn commit(position: i64) -> String {
    format!("{position:07x}{}", "a".repeat(33))
}

async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-releases-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let project = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    let new = NewProject {
        id: project,
        workspace_id: workspace,
        name: "Bali",
        prefix: "BAL",
        color: PROJECT_COLORS[0],
    };
    ProjectService::create_in(&mut tx, new).await.unwrap();
    tx.commit().await.unwrap();
    let repo = RepoService::new(&db)
        .create(NewRepo {
            project_id: project,
            name: "app",
            remote_url: "/tmp/app",
            vcs: "jj",
            base_bookmark: "main",
        })
        .await
        .unwrap();
    let tags: Vec<RecordedTag> = [("v0.1.2", 3), ("v0.1.3", 6)]
        .into_iter()
        .map(|(name, at)| RecordedTag {
            name: name.into(),
            revision: commit(at),
            tagged_at: None,
        })
        .collect();
    let line: Vec<String> = (1..=8).map(commit).collect();
    ReleaseHistoryService::new(&db)
        .record(repo, 1, &line, &tags)
        .await
        .unwrap();
    let world = World {
        engine: Engine::new(db),
        directory,
        workspace,
        project,
        repo,
    };
    for (number, at) in [(1, 2), (2, 4), (3, 7)] {
        world
            .task(number, Some(world.repo), "done", Some(commit(at)))
            .await;
    }
    world
}

impl World {
    async fn task(
        &self,
        number: i64,
        repo: Option<Uuid>,
        status: &str,
        merge: Option<String>,
    ) -> Uuid {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        sqlx::query(
            "insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, merge_revision, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, 'Task', ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(self.workspace)
        .bind(self.project)
        .bind(repo)
        .bind(format!("BAL-{number}"))
        .bind(number)
        .bind(status)
        .bind(merge)
        .bind(&now)
        .bind(&now)
        .execute(&self.engine.db.pool)
        .await
        .unwrap();
        id
    }

    /// A run caller on a new in-progress task with repository `repo`.
    async fn run_caller(&self, number: i64, repo: Option<Uuid>) -> Caller {
        let issue = self.task(number, repo, "in_progress", None).await;
        let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
        let now = now_rfc3339();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Dev','pi','model-x',?,?)")
            .bind(agent).bind(self.workspace).bind(&now).bind(&now).execute(&self.engine.db.pool).await.unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','running','model-x',?)")
            .bind(run).bind(issue).bind(repo).bind(agent).bind(&now).execute(&self.engine.db.pool).await.unwrap();
        let run: Run = sqlx::query_as("select * from runs where id = ?")
            .bind(run)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
        let issue = IssueService::new(&self.engine.db).get(issue).await.unwrap();
        Caller::Run {
            run: Box::new(run),
            issue: Box::new(issue),
        }
    }

    async fn person(&self) -> Caller {
        Caller::Person {
            user: self.engine.db.local_user_id().await.unwrap(),
        }
    }

    /// `run_call` as `handle` makes it, after the tool is found and its
    /// arguments are validated.
    async fn call(&self, caller: &Caller, tool: &str, arguments: Value) -> anyhow::Result<Value> {
        let kind = match caller {
            Caller::Run { .. } => Kind::Run,
            _ => Kind::Person,
        };
        let found = tools::find(kind, tool, false).unwrap_or_else(|| panic!("{tool} is offered"));
        let args = tools::validate(found, Some(&arguments)).unwrap();
        run_call(&self.engine, caller, tool, &args, &mut Touched::default()).await
    }
}

fn keys(tasks: &Value) -> Vec<&str> {
    tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["key"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn a_person_lists_releases_and_previews_one_by_repository_id() {
    let w = world().await;
    let person = w.person().await;
    let repository = w.repo.to_string();

    let listed = w
        .call(
            &person,
            "list_releases",
            json!({ "repository": repository }),
        )
        .await
        .unwrap();
    assert_eq!(listed["known"], true);
    assert_eq!(listed["suggested_version"], "v0.1.4");
    assert_eq!(listed["releases"][0]["tag"], "v0.1.3");
    assert_eq!(listed["releases"][0]["previous_tag"], "v0.1.2");
    assert_eq!(keys(&listed["releases"][0]["tasks"]), ["BAL-2"]);
    assert_eq!(keys(&listed["releases"][1]["tasks"]), ["BAL-1"]);
    assert_eq!(keys(&listed["unreleased"]), ["BAL-3"]);
    let task = &listed["unreleased"][0];
    assert_eq!(task["title"], "Task");
    assert_eq!(task["merge_revision"], commit(7));
    assert_eq!(task["on_base"], true);

    let preview = w
        .call(
            &person,
            "preview_release",
            json!({ "repository": repository, "commit": &commit(7)[..7] }),
        )
        .await
        .unwrap();
    assert_eq!(preview["revision"], commit(7));
    assert_eq!(preview["previous_tag"], "v0.1.3");
    assert_eq!(keys(&preview["tasks"]), ["BAL-3"]);
}

#[tokio::test]
async fn a_person_is_refused_a_repository_outside_their_workspaces() {
    let w = world().await;
    let other = Uuid::now_v7();
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(other)
    .bind(now_rfc3339())
    .execute(&w.engine.db.pool)
    .await
    .unwrap();
    sqlx::query("update projects set workspace_id = ? where id = ?")
        .bind(other)
        .bind(w.project)
        .execute(&w.engine.db.pool)
        .await
        .unwrap();
    let person = w.person().await;

    for repository in [w.repo.to_string(), Uuid::now_v7().to_string(), "app".into()] {
        let refused = w
            .call(
                &person,
                "list_releases",
                json!({ "repository": repository }),
            )
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(refused, format!("no such repository: {repository}"));
    }
}

#[tokio::test]
async fn a_run_reads_its_own_repository_or_one_of_its_project_by_name() {
    let w = world().await;
    let own = w.run_caller(10, Some(w.repo)).await;

    let listed = w.call(&own, "list_releases", json!({})).await.unwrap();
    assert_eq!(keys(&listed["unreleased"]), ["BAL-3"]);
    let preview = w
        .call(&own, "preview_release", json!({ "prerelease": true }))
        .await
        .unwrap();
    assert_eq!(preview["revision"], commit(8));
    assert_eq!(keys(&preview["tasks"]), ["BAL-3"]);

    let repo_less = w.run_caller(11, None).await;
    let refused = w
        .call(&repo_less, "list_releases", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("name one"), "{refused}");
    let named = w
        .call(&repo_less, "list_releases", json!({ "repository": "app" }))
        .await
        .unwrap();
    assert_eq!(named["releases"][0]["tag"], "v0.1.3");
    let unknown = w
        .call(&repo_less, "list_releases", json!({ "repository": "web" }))
        .await
        .unwrap_err()
        .to_string();
    assert!(unknown.contains("no repository web"), "{unknown}");
}
