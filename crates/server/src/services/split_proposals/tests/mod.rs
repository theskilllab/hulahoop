use super::*;
use crate::services::testing::TestDb;

/// A database with one agent, a task and a run of it on that task.
async fn planning() -> (TestDb, NewIds) {
    let (db, workspace) = TestDb::new("splits").await;
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Architect','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','todo',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','running','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(now).execute(&db.pool).await.unwrap();
    let ids = NewIds {
        workspace,
        issue,
        run,
        agent,
    };
    (db, ids)
}

struct NewIds {
    workspace: Uuid,
    issue: Uuid,
    run: Uuid,
    agent: Uuid,
}

fn proposed(ids: &NewIds) -> NewSplitProposal<'static> {
    NewSplitProposal {
        workspace_id: ids.workspace,
        issue_id: ids.issue,
        run_id: ids.run,
        agent_id: ids.agent,
        reason: "The parts ship apart.",
        entries: "[]",
    }
}

#[tokio::test]
async fn one_of_two_people_who_decide_at_once_wins() {
    let (db, ids) = planning().await;
    let splits = SplitProposalService::new(&db);
    let filed = splits.create(proposed(&ids)).await.unwrap();
    assert_eq!(filed.state, "open");
    assert_eq!(splits.for_run(ids.run).await.unwrap().unwrap().id, filed.id);
    assert_eq!(
        splits.open_of(ids.issue).await.unwrap().unwrap().id,
        filed.id
    );

    let person = Some(Uuid::now_v7());
    assert!(splits
        .decide(filed.id, "accepted", person, None)
        .await
        .unwrap());
    assert!(!splits
        .decide(filed.id, "dismissed", person, Some("late"))
        .await
        .unwrap());
    let decided = splits.get(filed.id).await.unwrap();
    assert_eq!(
        (decided.state.as_str(), decided.dismiss_reason),
        ("accepted", None)
    );
    assert!(splits.open_of(ids.issue).await.unwrap().is_none());
    assert_eq!(
        splits.newest_of(ids.issue).await.unwrap().unwrap().id,
        filed.id
    );
}

#[tokio::test]
async fn reopen_brings_back_only_an_accepted_proposal() {
    let (db, ids) = planning().await;
    let splits = SplitProposalService::new(&db);
    let filed = splits.create(proposed(&ids)).await.unwrap();
    splits
        .decide(filed.id, "accepted", None, None)
        .await
        .unwrap();
    splits.reopen(filed.id).await.unwrap();
    assert_eq!(splits.get(filed.id).await.unwrap().state, "open");

    splits
        .decide(filed.id, "dismissed", None, Some("no"))
        .await
        .unwrap();
    splits.reopen(filed.id).await.unwrap();
    let dismissed = splits.get(filed.id).await.unwrap();
    assert_eq!(dismissed.state, "dismissed");
    assert_eq!(dismissed.dismiss_reason.as_deref(), Some("no"));
}

#[tokio::test]
async fn a_run_files_one_proposal() {
    let (db, ids) = planning().await;
    let splits = SplitProposalService::new(&db);
    splits.create(proposed(&ids)).await.unwrap();
    assert!(splits.create(proposed(&ids)).await.is_err());
}
