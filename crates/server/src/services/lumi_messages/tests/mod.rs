use super::*;
use crate::services::projects::NewProject;
use crate::services::repos::NewRepo;
use crate::services::testing::TestDb;
use crate::services::{ProjectService, RepoService, RunnerJobService};
use crate::tenancy::PROJECT_COLORS;
use chrono::Utc;
use serde_json::json;

/// An empty database with its local workspace.
async fn workspace() -> (TestDb, Uuid) {
    let (db, workspace) = TestDb::new("lumi").await;
    (db, workspace)
}

/// A queued Lumi job to answer. A reply names the job it answers, and the
/// database requires that job to exist.
async fn job(db: &Db, workspace_id: Uuid) -> Uuid {
    let project_id = Uuid::now_v7();
    // A prefix of its own, so a test can make more than one.
    let prefix = project_id.simple().to_string()[27..].to_uppercase();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id: project_id,
            workspace_id,
            name: "Bali",
            prefix: &prefix,
            color: PROJECT_COLORS[0],
        },
    )
    .await
    .unwrap();
    let repo = RepoService::create_in(
        &mut tx,
        NewRepo {
            project_id,
            name: "app",
            remote_url: "https://github.com/example/thing",
            vcs: "jj",
            base_bookmark: "main",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    RunnerJobService::new(db)
        .queue(repo, None, "lumi", json!({}))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_question_and_its_answer_read_back_in_order() {
    let (db, workspace) = workspace().await;
    let messages = LumiMessageService::new(&db);
    let job = job(&db, workspace).await;
    let asker = db.local_user_id().await.unwrap();
    let asked = messages
        .ask(workspace, "what is late?", Some("Task HUL-3"), asker, job)
        .await
        .unwrap();
    let question = messages.get(asked).await.unwrap();
    assert_eq!(
        (question.asked_by, question.answer_job_id),
        (Some(asker), Some(job))
    );
    let mut tx = db.pool.begin().await.unwrap();
    assert!(LumiMessageService::reply_in(
        &mut tx,
        workspace,
        "nothing is",
        ReplyLists::default(),
        job
    )
    .await
    .unwrap());
    tx.commit().await.unwrap();

    let all = messages.list(workspace).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!((all[0].id, all[0].role.as_str()), (asked, "user"));
    assert_eq!(all[0].context.as_deref(), Some("Task HUL-3"));
    assert_eq!(all[1].role, "lumi");
    assert_eq!(all[1].proposal_state, None, "no proposal, no state");
    let last: Vec<String> = messages
        .latest(workspace, 1)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.body)
        .collect();
    assert_eq!(last, ["nothing is"]);
}

#[tokio::test]
async fn a_job_answers_once() {
    let (db, workspace) = workspace().await;
    let job = job(&db, workspace).await;
    let mut tx = db.pool.begin().await.unwrap();
    assert!(
        LumiMessageService::reply_in(&mut tx, workspace, "first", ReplyLists::default(), job)
            .await
            .unwrap()
    );
    assert!(
        !LumiMessageService::reply_in(&mut tx, workspace, "again", ReplyLists::default(), job)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    assert_eq!(
        LumiMessageService::new(&db)
            .list(workspace)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_proposal_is_open_until_it_is_applied_or_dismissed() {
    let (db, workspace) = workspace().await;
    let messages = LumiMessageService::new(&db);
    for _ in 0..2 {
        sqlx::query(
            "insert into lumi_messages (id, workspace_id, role, body, proposal, proposal_state, created_at)
             values (?, ?, 'lumi', 'I suggest', '{\"items\":[]}', 'open', ?)",
        )
        .bind(Uuid::now_v7())
        .bind(workspace)
        .bind(Utc::now().to_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    }
    let all = messages.list(workspace).await.unwrap();
    assert!(all
        .iter()
        .all(|m| m.proposal_state.as_deref() == Some("open")));

    assert_eq!(
        messages
            .mark_applied(all[0].id)
            .await
            .unwrap()
            .proposal_state
            .as_deref(),
        Some("applied")
    );
    assert_eq!(
        messages
            .dismiss(all[1].id)
            .await
            .unwrap()
            .proposal_state
            .as_deref(),
        Some("dismissed")
    );
    // Dismissing does not undo an applied proposal.
    assert_eq!(
        messages
            .dismiss(all[0].id)
            .await
            .unwrap()
            .proposal_state
            .as_deref(),
        Some("applied")
    );
    assert!(messages.get(Uuid::now_v7()).await.is_err());
}
