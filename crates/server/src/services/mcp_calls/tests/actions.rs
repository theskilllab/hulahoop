use super::super::NewMcpCall;
use crate::db::{now_rfc3339, Db};
use crate::services::testing::TestDb;
use crate::services::McpCallService;
use uuid::Uuid;

async fn task(db: &Db, workspace: Uuid, key: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,1,?,'todo',?,?)")
        .bind(id).bind(workspace).bind(key).bind(format!("Task {key}")).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    id
}

async fn user(db: &Db) -> Uuid {
    sqlx::query_scalar("select id from users limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

/// One recorded call. `job` is the Lumi job, or `None` for a person's call.
struct Call<'a> {
    job: Option<Uuid>,
    tool: &'a str,
    issue: Option<Uuid>,
    error: Option<&'a str>,
    undo: Option<&'a str>,
}

async fn record(db: &Db, user: Uuid, call: Call<'_>) {
    McpCallService::new(db)
        .record(NewMcpCall {
            workspace_id: None,
            run_id: None,
            issue_id: call.issue,
            user_id: Some(user),
            lumi_job_id: call.job,
            caller: if call.job.is_some() { "lumi" } else { "person" },
            tool: call.tool,
            arguments: "{}",
            error: call.error,
            undo: call.undo,
            artifact_id: None,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_jobs_calls_come_oldest_first_with_their_task_and_person() {
    let (db, workspace) = TestDb::new("mcp-calls-actions-job").await;
    let (issue, person) = (task(&db, workspace, "A-1").await, user(&db).await);
    let (job, other) = (Uuid::now_v7(), Uuid::now_v7());
    for (job, tool, issue, error) in [
        (job, "move_task", Some(issue), Some("not declared")),
        (job, "create_task", None, None),
        (other, "retry_run", Some(issue), None),
    ] {
        let call = Call {
            job: Some(job),
            tool,
            issue,
            error,
            undo: None,
        };
        record(&db, person, call).await;
    }

    let calls = McpCallService::new(&db).actions_of_job(job).await.unwrap();
    let tools: Vec<&str> = calls.iter().map(|call| call.tool.as_str()).collect();
    assert_eq!(tools, ["move_task", "create_task"], "only the job's own");
    assert!(!calls[0].ok);
    assert_eq!(calls[0].error.as_deref(), Some("not declared"));
    assert_eq!(calls[0].key.as_deref(), Some("A-1"));
    assert_eq!(calls[0].title.as_deref(), Some("Task A-1"));
    assert_eq!(calls[0].user_id, Some(person));
    assert!(calls[0].user_name.is_some());
    assert_eq!((calls[1].issue_id, calls[1].key.as_deref()), (None, None));
}

#[tokio::test]
async fn a_tasks_actions_are_lumis_working_calls_other_than_comments() {
    let (db, workspace) = TestDb::new("mcp-calls-actions-task").await;
    let (issue, elsewhere) = (
        task(&db, workspace, "A-1").await,
        task(&db, workspace, "A-2").await,
    );
    let (person, job) = (user(&db).await, Some(Uuid::now_v7()));
    let calls = [
        (job, "retry_run", issue, None),
        (job, "comment", issue, None),
        (job, "move_task", issue, Some("refused")),
        (job, "set_priority", elsewhere, None),
        (None, "set_priority", issue, None),
        (job, "set_priority", issue, None),
    ];
    for (job, tool, issue, error) in calls {
        let call = Call {
            job,
            tool,
            issue: Some(issue),
            error,
            undo: None,
        };
        record(&db, person, call).await;
    }

    let listed = McpCallService::new(&db)
        .actions_on_task(issue)
        .await
        .unwrap();
    let tools: Vec<&str> = listed.iter().map(|call| call.tool.as_str()).collect();
    assert_eq!(tools, ["retry_run", "set_priority"]);
    assert!(listed.iter().all(|call| call.ok));
}

/// The inverse call is stored as given, never cut, so an old body comes back
/// whole (P11).
const UNDO: &str = r#"{"tool":"set_priority","arguments":{"task":"x","priority":"low"}}"#;

async fn newest_call(db: &Db) -> Uuid {
    sqlx::query_scalar("select id from mcp_calls order by created_at desc, rowid desc limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_lumi_call_is_read_by_id_with_its_caller_and_undo() {
    let (db, workspace) = TestDb::new("mcp-calls-actions-lumi-call").await;
    let (issue, person) = (task(&db, workspace, "A-1").await, user(&db).await);
    let long = format!(
        r#"{{"tool":"update_task","arguments":{{"task":"x","body":"{}"}}}}"#,
        "b".repeat(6000)
    );
    let call = Call {
        job: Some(Uuid::now_v7()),
        tool: "update_task",
        issue: Some(issue),
        error: None,
        undo: Some(&long),
    };
    record(&db, person, call).await;
    let id = newest_call(&db).await;

    let calls = McpCallService::new(&db);
    let read = calls.lumi_call(id).await.unwrap().expect("the call");
    assert_eq!(read.caller, "lumi");
    assert_eq!(read.undo.as_deref(), Some(long.as_str()), "never cut");
    assert!(read.undone_at.is_none());
    assert!(calls.lumi_call(Uuid::now_v7()).await.unwrap().is_none());
}

#[tokio::test]
async fn an_undo_is_claimed_once_and_released_on_a_refusal() {
    let (db, workspace) = TestDb::new("mcp-calls-actions-claim").await;
    let (issue, person) = (task(&db, workspace, "A-1").await, user(&db).await);
    let call = Call {
        job: Some(Uuid::now_v7()),
        tool: "set_priority",
        issue: Some(issue),
        error: None,
        undo: Some(UNDO),
    };
    record(&db, person, call).await;
    let id = newest_call(&db).await;
    let calls = McpCallService::new(&db);

    assert!(calls.claim_undo(id).await.unwrap(), "the first claim wins");
    assert!(!calls.claim_undo(id).await.unwrap(), "a second claim loses");
    let claimed = calls.lumi_call(id).await.unwrap().unwrap();
    assert!(claimed.undone_at.is_some());
    assert!(
        calls.actions_on_task(issue).await.unwrap().is_empty(),
        "a task's actions leave out an undone change"
    );

    calls.release_undo(id).await.unwrap();
    let released = calls.lumi_call(id).await.unwrap().unwrap();
    assert!(released.undone_at.is_none());
    assert_eq!(calls.actions_on_task(issue).await.unwrap().len(), 1);
    assert!(
        calls.claim_undo(id).await.unwrap(),
        "released, it can be claimed again"
    );
}
