use super::*;
use crate::services::testing::TestDb;
use crate::services::RunService;

/// A database with one task, one agent and `count` failed runs on it, oldest
/// first.
async fn runs(count: usize) -> (TestDb, Uuid, Vec<Uuid>) {
    let (db, workspace) = TestDb::new("remedies").await;
    let (agent, issue) = (Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let mut ids = Vec::new();
    for minute in 0..count {
        let id = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','failed','model-x',?)")
            .bind(id).bind(issue).bind(agent)
            .bind(format!("2026-12-01T10:{minute:02}:00+00:00"))
            .execute(&db.pool).await.unwrap();
        ids.push(id);
    }
    (db, issue, ids)
}

async fn remedy(db: &Db, issue: Uuid, failed: Uuid, remedy: &str, next: Option<Uuid>) {
    RemedyService::new(db)
        .record(NewRemedy {
            run_id: failed,
            issue_id: issue,
            reading: "network",
            source: "model",
            decision_id: None,
            remedy,
            next_run_id: next,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn the_chain_walks_back_through_every_automatic_run() {
    let (db, issue, ids) = runs(3).await;
    remedy(&db, issue, ids[0], "again", Some(ids[1])).await;
    remedy(&db, issue, ids[1], "again_after", Some(ids[2])).await;
    let remedies = RemedyService::new(&db);

    assert_eq!(
        remedies.chain(ids[2]).await.unwrap(),
        ["again_after", "again"]
    );
    assert_eq!(remedies.chain(ids[1]).await.unwrap(), ["again"]);
    assert!(
        remedies.chain(ids[0]).await.unwrap().is_empty(),
        "a run nobody started again by itself has no chain"
    );
}

#[tokio::test]
async fn a_remedy_that_started_nothing_ends_the_chain() {
    let (db, issue, ids) = runs(2).await;
    remedy(&db, issue, ids[0], "tell_person", None).await;

    assert!(RemedyService::new(&db)
        .chain(ids[1])
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_run_started_by_a_remedy_is_not_an_attempt() {
    let (db, issue, ids) = runs(2).await;
    let since = "1970-01-01T00:00:00Z";
    assert_eq!(
        RunService::new(&db)
            .attempts_since(issue, since)
            .await
            .unwrap(),
        2
    );

    remedy(&db, issue, ids[0], "again", Some(ids[1])).await;

    assert_eq!(
        RunService::new(&db)
            .attempts_since(issue, since)
            .await
            .unwrap(),
        1
    );
}
