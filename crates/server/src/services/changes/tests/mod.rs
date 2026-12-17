use super::*;
use crate::services::testing::TestDb;
use sqlx::AssertSqlSafe;

async fn rowid(db: &TestDb, table: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(format!("select max(rowid) from {table}")))
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_row_is_placed_by_the_nearest_thing_it_points_at() {
    let (db, workspace) = TestDb::new("changes").await;
    let changes = ChangeService::new(&db.pool);
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','running','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(now).execute(&db.pool).await.unwrap();

    let issues = changes.plan("issues").await.unwrap().unwrap();
    let task = changes
        .locate(&issues, rowid(&db, "issues").await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (task.workspace_id, task.issue_id, task.run_id),
        (Some(workspace), Some(issue), None)
    );
    assert_eq!(task.fingerprint, None, "only runs are fingerprinted");

    // A run has no workspace column: it is found through its task.
    let runs = changes.plan("runs").await.unwrap().unwrap();
    let at = rowid(&db, "runs").await;
    let found = changes.locate(&runs, at).await.unwrap().unwrap();
    assert_eq!(
        (found.workspace_id, found.issue_id, found.run_id),
        (Some(workspace), Some(issue), Some(run))
    );

    assert!(changes.locate(&runs, at + 1000).await.unwrap().is_none());
    assert!(changes.plan("no_such_table").await.unwrap().is_none());
}

#[tokio::test]
async fn a_heartbeat_does_not_change_a_runs_fingerprint_and_a_status_does() {
    let (db, workspace) = TestDb::new("changes").await;
    let changes = ChangeService::new(&db.pool);
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','running','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(now).execute(&db.pool).await.unwrap();
    let plan = changes.plan("runs").await.unwrap().unwrap();
    let at = rowid(&db, "runs").await;
    let print = |located: Option<Located>| located.unwrap().fingerprint.unwrap();
    let before = print(changes.locate(&plan, at).await.unwrap());

    sqlx::query(
        "update runs set last_heartbeat_at = ?, pid = 41, peak_memory_bytes = 9 where id = ?",
    )
    .bind(now)
    .bind(run)
    .execute(&db.pool)
    .await
    .unwrap();
    assert_eq!(print(changes.locate(&plan, at).await.unwrap()), before);

    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(run)
        .execute(&db.pool)
        .await
        .unwrap();
    assert_ne!(print(changes.locate(&plan, at).await.unwrap()), before);
}
