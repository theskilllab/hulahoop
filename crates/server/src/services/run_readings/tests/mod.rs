use super::*;
use crate::services::testing::TestDb;

const NOW: &str = "2026-12-09T09:00:00+00:00";

/// A task with one failed run and that run's note pinned on it.
async fn failed_run(db: &Db, workspace: Uuid, status: &str) -> (Uuid, Uuid) {
    let (agent, issue, run, note) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(NOW).bind(NOW).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task',?,?,?)")
        .bind(issue).bind(workspace).bind(status).bind(NOW).bind(NOW).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','failed','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(NOW).execute(&db.pool).await.unwrap();
    sqlx::query("insert into comments (id, issue_id, author_type, body, pinned, created_at, run_id) values (?,?,'server','failed',1,?,?)")
        .bind(note).bind(issue).bind(NOW).bind(run).execute(&db.pool).await.unwrap();
    sqlx::query("update issues set pinned_comment_id = ? where id = ?")
        .bind(note)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();
    (issue, run)
}

fn reading(run_id: Uuid, cause: &str) -> NewRunReading<'_> {
    NewRunReading {
        run_id,
        cause,
        quote: "CONFLICT (content): Merge conflict in Cargo.lock",
        quote_from: "setup_log",
        action: None,
        model: "typesafe/jev-1.14",
        probability: 0.91,
    }
}

#[tokio::test]
async fn a_run_keeps_its_first_reading() {
    let (db, workspace) = TestDb::new("run-readings").await;
    let (_, run) = failed_run(&db, workspace, "blocked").await;
    let readings = RunReadingService::new(&db);

    readings.record(reading(run, "conflict")).await.unwrap();
    readings.record(reading(run, "other")).await.unwrap();

    let stored = readings.of_run(run).await.unwrap().expect("a reading");
    assert_eq!(stored.cause, "conflict");
    assert_eq!(stored.quote_from, "setup_log");
    assert_eq!(stored.action, None);
    assert!(readings.of_run(Uuid::now_v7()).await.unwrap().is_none());
}

#[tokio::test]
async fn a_blocked_task_gives_its_pinned_runs_reading_and_no_other() {
    let (db, workspace) = TestDb::new("run-readings-blocked").await;
    let (blocked, run) = failed_run(&db, workspace, "blocked").await;
    let readings = RunReadingService::new(&db);
    assert!(readings.of_blocked_issue(blocked).await.unwrap().is_none());

    readings.record(reading(run, "conflict")).await.unwrap();
    let found = readings.of_blocked_issue(blocked).await.unwrap();
    assert_eq!(found.map(|reading| reading.run_id), Some(run));

    sqlx::query("update issues set status = 'in_progress' where id = ?")
        .bind(blocked)
        .execute(&db.pool)
        .await
        .unwrap();
    assert!(
        readings.of_blocked_issue(blocked).await.unwrap().is_none(),
        "a task that is not blocked is not stuck"
    );
}
