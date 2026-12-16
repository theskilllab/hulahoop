use super::*;
use crate::services::testing::TestDb;

mod active;
mod life;
mod queue;
mod reports;
mod rooms;
mod turn;

/// A database with one agent and one task that has no repository.
async fn task() -> (TestDb, Uuid, Uuid) {
    let (db, workspace) = TestDb::new("runs").await;
    let (agent, issue) = (Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    (db, issue, agent)
}

/// A run on the task, created at `minute` past ten, with a head when given.
async fn run(
    db: &Db,
    issue: Uuid,
    agent: Uuid,
    minute: u8,
    status: &str,
    head: Option<&str>,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_bookmark, head_revision, created_at) values (?,?,?,1,'main','prompt','/tmp',?,'model-x',?,?,?)")
        .bind(id).bind(issue).bind(agent).bind(status)
        .bind(head.map(|head| format!("issue/{head}"))).bind(head)
        .bind(format!("2026-12-01T10:{minute:02}:00+00:00"))
        .execute(&db.pool).await.unwrap();
    id
}

#[tokio::test]
async fn a_missing_run_is_none_from_find_and_an_error_from_get() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = run(&db, issue, agent, 0, "succeeded", None).await;

    assert_eq!(runs.find(id).await.unwrap().map(|run| run.id), Some(id));
    assert_eq!(runs.get(id).await.unwrap().agent_id, agent);
    let missing = Uuid::now_v7();
    assert!(runs.find(missing).await.unwrap().is_none());
    assert!(runs
        .get(missing)
        .await
        .unwrap_err()
        .to_string()
        .contains("not found"));
    assert_eq!(
        runs.created_at(id).await.unwrap().as_deref(),
        Some("2026-12-01T10:00:00+00:00")
    );
}

#[tokio::test]
async fn the_live_run_is_the_queued_or_running_one() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    assert!(runs.live_on(issue).await.unwrap().is_none());

    let first = run(&db, issue, agent, 0, "failed", None).await;
    assert!(
        runs.live_on(issue).await.unwrap().is_none(),
        "a finished run is not live"
    );
    let queued = run(&db, issue, agent, 1, "queued", None).await;
    assert_eq!(
        runs.live_on(issue).await.unwrap().map(|run| run.id),
        Some(queued)
    );

    let all: Vec<Uuid> = runs
        .of_issue(issue)
        .await
        .unwrap()
        .iter()
        .map(|run| run.id)
        .collect();
    assert_eq!(all, [queued, first], "newest first");
    assert_eq!(
        runs.newest_of_issue(issue).await.unwrap().map(|run| run.id),
        Some(queued)
    );
    assert_eq!(
        runs.last_of_agent(agent)
            .await
            .unwrap()
            .map(|(status, _)| status)
            .as_deref(),
        Some("queued")
    );
    assert!(runs.last_of_agent(Uuid::now_v7()).await.unwrap().is_none());
}

#[tokio::test]
async fn the_newest_successful_run_can_require_a_head_and_leave_one_out() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let published = run(&db, issue, agent, 0, "succeeded", Some("aaa")).await;
    let bare = run(&db, issue, agent, 1, "succeeded", None).await;
    run(&db, issue, agent, 2, "failed", Some("ccc")).await;

    assert_eq!(
        runs.newest_succeeded(issue, false, None).await.unwrap(),
        Some(bare)
    );
    assert_eq!(
        runs.newest_succeeded(issue, true, None).await.unwrap(),
        Some(published)
    );
    assert_eq!(
        runs.newest_succeeded(issue, false, Some(bare))
            .await
            .unwrap(),
        Some(published)
    );
    assert_eq!(
        runs.newest_succeeded(issue, true, Some(published))
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn the_newest_head_is_the_last_one_published_whatever_the_run_became() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    assert_eq!(runs.newest_head_bookmark(issue).await.unwrap(), None);

    run(&db, issue, agent, 0, "succeeded", Some("aaa")).await;
    run(&db, issue, agent, 1, "failed", Some("bbb")).await;
    run(&db, issue, agent, 2, "succeeded", None).await;

    assert_eq!(
        runs.newest_head_bookmark(issue).await.unwrap().as_deref(),
        Some("issue/bbb")
    );
    assert_eq!(
        runs.newest_head_revision(issue).await.unwrap().as_deref(),
        Some("bbb")
    );
    assert_eq!(runs.count_in_repo(Uuid::now_v7()).await.unwrap(), 0);
}
