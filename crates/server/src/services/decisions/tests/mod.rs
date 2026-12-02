use super::*;
use crate::services::testing::TestDb;

#[tokio::test]
async fn a_decision_is_unused_until_marked_and_listed_oldest_first() {
    let (db, workspace) = TestDb::new("decisions").await;
    let decisions = DecisionService::new(&db);
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','failed','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(now).execute(&db.pool).await.unwrap();

    let asked = |kind, answer, error| NewDecision {
        run_id: run,
        issue_id: issue,
        kind,
        answer,
        probability: answer.map(|_| 0.9),
        marker: None,
        model: "small",
        latency_ms: 120,
        cost_usd: None,
        error,
    };
    let first = decisions
        .record(asked("failure", Some("provider"), None))
        .await
        .unwrap();
    decisions
        .record(asked("needs_person", None, Some("timed out")))
        .await
        .unwrap();
    decisions.mark_used(first).await.unwrap();

    let listed = decisions.of_run(run).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!((listed[0].kind.as_str(), listed[0].used), ("failure", true));
    assert_eq!((listed[1].answer.as_deref(), listed[1].used), (None, false));
    assert_eq!(listed[1].error.as_deref(), Some("timed out"));
    assert!(decisions.of_run(Uuid::now_v7()).await.unwrap().is_empty());
}
