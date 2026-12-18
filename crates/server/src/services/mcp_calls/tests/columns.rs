//! Reads that join another table keep the call's own columns apart from the
//! joined table's, and `list` narrows by the task and the run it is given.

use super::super::NewMcpCall;
use crate::db::{now_rfc3339, Db};
use crate::model::McpCall;
use crate::services::testing::TestDb;
use crate::services::{ArtifactService, McpCallService};
use uuid::Uuid;

async fn task(db: &Db, workspace: Uuid, key: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,1,?,'todo',?,?)")
        .bind(id).bind(workspace).bind(key).bind(format!("Task {key}")).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    id
}

async fn other_workspace(db: &Db) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(id)
    .bind(now_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    id
}

async fn running_job(db: &Db) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into runner_jobs (id, kind, payload, status, created_at) values (?, 'lumi', '{}', 'running', ?)")
        .bind(id)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

/// A run of `issue` by a new agent of `workspace`.
async fn run(db: &Db, workspace: Uuid, issue: Uuid) -> Uuid {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    let now = now_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(format!("Agent {agent}")).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','running','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(&now)
        .execute(&db.pool).await.unwrap();
    run
}

fn logged<'a>(tool: &'a str) -> NewMcpCall<'a> {
    NewMcpCall {
        workspace_id: None,
        run_id: None,
        issue_id: None,
        user_id: None,
        lumi_job_id: None,
        caller: "run",
        tool,
        arguments: "{}",
        error: None,
        undo: None,
        artifact_id: None,
    }
}

#[tokio::test]
async fn an_artifact_read_carries_the_artifacts_workspace_and_task_not_the_calls() {
    let (db, workspace) = TestDb::new("mcp-calls-artifact-columns").await;
    let (attached_to, named_by_call) = (
        task(&db, workspace, "A-1").await,
        task(&db, workspace, "A-2").await,
    );
    let elsewhere = other_workspace(&db).await;
    let artifact = ArtifactService::new(&db)
        .store(
            workspace,
            None,
            None,
            Some(attached_to),
            "Brief".into(),
            "brief.txt".into(),
            Some("text/plain".into()),
            b"Invented brief.\n",
        )
        .await
        .unwrap()
        .id;
    let job = running_job(&db).await;
    McpCallService::new(&db)
        .record(NewMcpCall {
            workspace_id: Some(elsewhere),
            issue_id: Some(named_by_call),
            lumi_job_id: Some(job),
            caller: "lumi",
            artifact_id: Some(artifact),
            ..logged("read_artifact")
        })
        .await
        .unwrap();

    let touches = McpCallService::new(&db)
        .artifacts_read_by_job(job)
        .await
        .unwrap();
    assert_eq!(touches.len(), 1);
    assert_eq!(touches[0].artifact_id, artifact);
    assert_eq!(
        (touches[0].workspace_id, touches[0].issue_id),
        (workspace, Some(attached_to)),
        "the artifact's own workspace and task, not the call's"
    );
    assert_eq!(touches[0].title, "Brief");
}

#[tokio::test]
async fn list_narrows_by_the_task_the_run_or_both() {
    let (db, workspace) = TestDb::new("mcp-calls-list-filters").await;
    let (first, second) = (
        task(&db, workspace, "L-1").await,
        task(&db, workspace, "L-2").await,
    );
    let (first_run, second_run) = (
        run(&db, workspace, first).await,
        run(&db, workspace, second).await,
    );
    let calls = McpCallService::new(&db);
    for (tool, issue, run) in [
        ("both", Some(first), Some(first_run)),
        ("task_only", Some(first), None),
        ("run_only", None, Some(first_run)),
        ("other_task", Some(second), Some(second_run)),
        ("nothing", None, None),
    ] {
        calls
            .record(NewMcpCall {
                issue_id: issue,
                run_id: run,
                ..logged(tool)
            })
            .await
            .unwrap();
    }

    let tools = |listed: Vec<McpCall>| -> Vec<String> {
        listed.into_iter().map(|call| call.tool).collect()
    };
    assert_eq!(
        tools(calls.list(None, None, 10).await.unwrap()),
        ["nothing", "other_task", "run_only", "task_only", "both"]
    );
    assert_eq!(
        tools(calls.list(Some(first), None, 10).await.unwrap()),
        ["task_only", "both"]
    );
    assert_eq!(
        tools(calls.list(None, Some(first_run), 10).await.unwrap()),
        ["run_only", "both"]
    );
    assert_eq!(
        tools(calls.list(Some(first), Some(first_run), 10).await.unwrap()),
        ["both"]
    );
    assert!(calls
        .list(Some(first), Some(second_run), 10)
        .await
        .unwrap()
        .is_empty());
}
