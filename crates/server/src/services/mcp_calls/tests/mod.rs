use super::*;
use crate::services::testing::TestDb;

mod actions;
mod columns;
mod lumi;

#[tokio::test]
async fn calls_are_listed_newest_first_and_a_failed_one_is_not_ok() {
    let (db, workspace) = TestDb::new("mcp-calls").await;
    let calls = McpCallService::new(&db);
    let user = sqlx::query_scalar::<_, Uuid>("select id from users limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    for (tool, error) in [("list_tasks", None), ("read_task", Some("no such task"))] {
        calls
            .record(NewMcpCall {
                workspace_id: Some(workspace),
                run_id: None,
                issue_id: None,
                user_id: Some(user),
                lumi_job_id: None,
                caller: "person",
                tool,
                arguments: "{}",
                error,
                undo: None,
                artifact_id: None,
            })
            .await
            .unwrap();
    }

    let listed = calls.list(None, None, 10).await.unwrap();
    let tools: Vec<&str> = listed.iter().map(|call| call.tool.as_str()).collect();
    assert_eq!(tools, ["read_task", "list_tasks"]);
    assert!(!listed[0].ok);
    assert_eq!(listed[0].error.as_deref(), Some("no such task"));
    assert!(listed[1].ok);
    assert_eq!(calls.list(None, None, 1).await.unwrap().len(), 1);
    assert!(calls
        .list(Some(Uuid::now_v7()), None, 10)
        .await
        .unwrap()
        .is_empty());
}
