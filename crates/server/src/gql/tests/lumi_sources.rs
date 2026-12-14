//! `LumiMessage.artifactSources`: the artifacts Lumi read for an answer,
//! each once, first read first, at most eight, with what keeps each one;
//! a deleted artifact and one of another workspace are left out, and the
//! task sources are not changed by them.

use crate::db::{now_rfc3339, Db};
use crate::engine::Engine;
use crate::gql::testing::schema_as_owner;
use crate::services::lumi_messages::ReplyLists;
use crate::services::mcp_calls::NewMcpCall;
use crate::services::{ArtifactService, LumiMessageService, McpCallService};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

/// A workspace with a project "Alpha", its milestone "Launch" and its task
/// EX-1, and a second workspace; all content is invented.
struct Fixture {
    engine: Arc<Engine>,
    directory: PathBuf,
    workspace: Uuid,
    project: Uuid,
    milestone: Uuid,
    task: Uuid,
    second: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn fixture(tag: &str) -> Fixture {
    let directory = env::temp_dir().join(format!("hulahoop-gql-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, milestone, task, second) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = now_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Alpha','EX',?)")
        .bind(project).bind(workspace).bind(&now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into milestones (id, workspace_id, project_id, title, status, created_at, updated_at) values (?,?,?,'Launch','open',?,?)")
        .bind(milestone).bind(workspace).bind(project).bind(&now).bind(&now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,'EX-1',1,'Write the brief','todo',?,?)")
        .bind(task).bind(workspace).bind(project).bind(&now).bind(&now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?,'Second','second','SEC',?)")
        .bind(second).bind(&now).execute(&db.pool).await.unwrap();
    Fixture {
        engine: Arc::new(Engine::new(db)),
        directory,
        workspace,
        project,
        milestone,
        task,
        second,
    }
}

impl Fixture {
    fn db(&self) -> &Db {
        &self.engine.db
    }

    /// A file artifact of `workspace`, kept by `project` alone when one is
    /// given, else by nothing.
    async fn file(&self, workspace: Uuid, project: Option<Uuid>, title: &str) -> Uuid {
        ArtifactService::new(self.db())
            .store(
                workspace,
                project,
                None,
                None,
                title.into(),
                "notes.txt".into(),
                Some("text/plain".into()),
                b"Invented notes.\n",
            )
            .await
            .unwrap()
            .id
    }

    /// A document kept by the task or the milestone.
    async fn document(&self, title: &str, task: Option<Uuid>, milestone: Option<Uuid>) -> Uuid {
        ArtifactService::new(self.db())
            .create_document(
                self.workspace,
                title.into(),
                "notes".into(),
                "Invented.".into(),
                task,
                milestone,
                "Rosa Park".into(),
                false,
            )
            .await
            .unwrap()
            .id
    }

    /// A finished Lumi job that called `read_task` on `issue` (when given)
    /// and then `read_artifact` on each of `reads` in order, and its answer
    /// in the fixture's workspace.
    async fn answer(&self, issue: Option<Uuid>, reads: &[Uuid]) -> Uuid {
        let job = Uuid::now_v7();
        sqlx::query("insert into runner_jobs (id, kind, payload, status, created_at) values (?, 'lumi', '{}', 'done', ?)")
            .bind(job).bind(now_rfc3339()).execute(&self.db().pool).await.unwrap();
        if let Some(issue) = issue {
            self.call(job, "read_task", Some(issue), None).await;
        }
        for artifact in reads {
            self.call(job, "read_artifact", None, Some(*artifact)).await;
        }
        let mut connection = self.db().pool.acquire().await.unwrap();
        let lists = ReplyLists {
            chips: None,
            skipped: None,
        };
        let stored =
            LumiMessageService::reply_in(&mut connection, self.workspace, "Here.", lists, job)
                .await
                .unwrap();
        assert!(stored);
        job
    }

    async fn call(&self, job: Uuid, tool: &str, issue: Option<Uuid>, artifact: Option<Uuid>) {
        McpCallService::new(self.db())
            .record(NewMcpCall {
                workspace_id: Some(self.workspace),
                run_id: None,
                issue_id: issue,
                user_id: None,
                lumi_job_id: Some(job),
                caller: "lumi",
                tool,
                arguments: "{}",
                error: None,
                undo: None,
                artifact_id: artifact,
            })
            .await
            .unwrap();
    }

    /// The one answer's `sources` and `artifactSources`.
    async fn sources(&self) -> (Value, Value) {
        let query = format!(
            r#"{{ lumiMessages(workspaceId: "{}") {{ role sources {{ key }} artifactSources {{ artifactId title attachedTo }} }} }}"#,
            self.workspace
        );
        let response = schema_as_owner(self.engine.clone())
            .await
            .execute(query)
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().unwrap();
        let answers: Vec<&Value> = data["lumiMessages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "lumi")
            .collect();
        assert_eq!(answers.len(), 1, "{data}");
        (
            answers[0]["sources"].clone(),
            answers[0]["artifactSources"].clone(),
        )
    }

    async fn titles(&self) -> Vec<String> {
        let (_, artifacts) = self.sources().await;
        artifacts
            .as_array()
            .unwrap_or_else(|| panic!("no artifactSources: {artifacts}"))
            .iter()
            .map(|source| source["title"].as_str().unwrap().to_string())
            .collect()
    }
}

#[tokio::test]
async fn each_artifact_is_listed_once_first_read_first() {
    let f = fixture("lumi-sources-once").await;
    let brief = f.file(f.workspace, None, "Brief").await;
    let spec = f.file(f.workspace, None, "Spec").await;
    f.answer(None, &[spec, brief, spec, brief]).await;
    let (_, artifacts) = f.sources().await;
    assert_eq!(artifacts[0]["artifactId"], spec.to_string(), "{artifacts}");
    assert_eq!(f.titles().await, ["Spec", "Brief"]);
}

#[tokio::test]
async fn at_most_eight_artifacts_are_listed() {
    let f = fixture("lumi-sources-eight").await;
    let mut reads = Vec::new();
    for n in 1..=10 {
        reads.push(f.file(f.workspace, None, &format!("Note {n}")).await);
    }
    f.answer(None, &reads).await;
    let expected: Vec<String> = (1..=8).map(|n| format!("Note {n}")).collect();
    assert_eq!(f.titles().await, expected);
}

#[tokio::test]
async fn attached_to_names_the_milestone_the_task_the_project_or_nothing() {
    let f = fixture("lumi-sources-attached").await;
    let reads = [
        f.document("Launch notes", None, Some(f.milestone)).await,
        f.document("Task plan", Some(f.task), None).await,
        f.file(f.workspace, Some(f.project), "Design brief").await,
        f.file(f.workspace, None, "Loose page").await,
    ];
    f.answer(None, &reads).await;
    let (_, artifacts) = f.sources().await;
    let attached: Vec<(&str, &str)> = artifacts
        .as_array()
        .unwrap_or_else(|| panic!("no artifactSources: {artifacts}"))
        .iter()
        .map(|source| {
            (
                source["title"].as_str().unwrap(),
                source["attachedTo"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        attached,
        [
            ("Launch notes", "Launch"),
            ("Task plan", "EX-1"),
            ("Design brief", "Alpha"),
            ("Loose page", ""),
        ]
    );
}

#[tokio::test]
async fn a_deleted_artifact_is_gone() {
    let f = fixture("lumi-sources-deleted").await;
    let kept = f.file(f.workspace, None, "Kept").await;
    let gone = f.file(f.workspace, None, "Gone").await;
    f.answer(None, &[gone, kept]).await;
    ArtifactService::new(f.db()).delete(gone).await.unwrap();
    assert_eq!(f.titles().await, ["Kept"]);
}

#[tokio::test]
async fn an_artifact_of_another_workspace_is_left_out() {
    let f = fixture("lumi-sources-workspace").await;
    let own = f.file(f.workspace, None, "Own notes").await;
    let elsewhere = f.file(f.second, None, "Elsewhere notes").await;
    f.answer(None, &[elsewhere, own]).await;
    assert_eq!(f.titles().await, ["Own notes"]);
}

#[tokio::test]
async fn task_sources_are_unchanged_by_artifact_reads() {
    let f = fixture("lumi-sources-tasks").await;
    let plan = f.document("Task plan", Some(f.task), None).await;
    f.answer(Some(f.task), &[plan]).await;
    let (tasks, artifacts) = f.sources().await;
    assert_eq!(tasks, json!([{"key": "EX-1"}]));
    assert_eq!(
        artifacts,
        json!([{"artifactId": plan.to_string(), "title": "Task plan", "attachedTo": "EX-1"}])
    );
}
