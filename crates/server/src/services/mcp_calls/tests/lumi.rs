use super::super::NewMcpCall;
use crate::db::{now_rfc3339, Db};
use crate::services::testing::TestDb;
use crate::services::McpCallService;
use uuid::Uuid;

async fn job(db: &Db, status: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into runner_jobs (id, kind, payload, status, created_at) values (?, 'lumi', '{}', ?, ?)")
        .bind(id)
        .bind(status)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn task(db: &Db, workspace: Uuid, key: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,1,?,'todo',?,?)")
        .bind(id).bind(workspace).bind(key).bind(format!("Task {key}")).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    id
}

async fn call(db: &Db, job: Uuid, tool: &str, issue: Option<Uuid>, error: Option<&str>) {
    McpCallService::new(db)
        .record(NewMcpCall {
            workspace_id: None,
            run_id: None,
            issue_id: issue,
            user_id: None,
            lumi_job_id: Some(job),
            caller: "lumi",
            tool,
            arguments: "{}",
            error,
            undo: None,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_jobs_touches_are_its_working_calls_that_named_a_task() {
    let (db, workspace) = TestDb::new("mcp-calls-lumi").await;
    let (first, second) = (
        task(&db, workspace, "A-1").await,
        task(&db, workspace, "A-2").await,
    );
    let running = job(&db, "running").await;
    let other = job(&db, "running").await;
    call(&db, running, "read_task", Some(first), None).await;
    call(&db, running, "read_task", Some(second), Some("refused")).await;
    call(&db, running, "list_notes", None, None).await;
    call(&db, other, "read_task", Some(second), None).await;

    let calls = McpCallService::new(&db);
    let touched = calls.touched_by_job(running).await.unwrap();
    let keys: Vec<&str> = touched.iter().map(|touch| touch.key.as_str()).collect();
    assert_eq!(keys, ["A-1"]);
    assert_eq!(touched[0].title, "Task A-1");

    let reading = calls.reading_of_job(running).await.unwrap().unwrap();
    assert_eq!(
        reading.issue_id, second,
        "the newest call that named a task"
    );
}

#[tokio::test]
async fn a_finished_job_reads_nothing() {
    let (db, workspace) = TestDb::new("mcp-calls-lumi-done").await;
    let issue = task(&db, workspace, "A-1").await;
    let done = job(&db, "done").await;
    call(&db, done, "read_task", Some(issue), None).await;
    let calls = McpCallService::new(&db);
    assert!(calls.reading_of_job(done).await.unwrap().is_none());
    assert_eq!(calls.touched_by_job(done).await.unwrap().len(), 1);
}
