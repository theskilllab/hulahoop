//! What is stored when the runner reports how it read Lumi's answer. An
//! answer that was not in the expected format is shown as written, with a
//! note saying so and never with a proposal.
use super::named_tasks::workspace;
use crate::engine::Engine;
use crate::model::LumiMessage;
use crate::services::testing::TestDb;
use crate::services::{IssueService, LumiMessageService, RunnerJobService};
use serde_json::{json, Value};
use uuid::Uuid;

const NOTE: &str =
    "_Lumi's answer was not in the expected format, so it is shown as written, without a proposal._";

/// Ask Lumi on HUL-94 and complete the job with `result`. Returns Lumi's
/// stored reply and the comment posted on the task.
async fn answer(
    db: &TestDb,
    engine: &Engine,
    workspace: Uuid,
    result: Value,
) -> (LumiMessage, String) {
    let issue = IssueService::new(db)
        .find_by_key(workspace, "HUL-94")
        .await
        .unwrap()
        .unwrap();
    engine
        .ask_lumi_about(
            workspace,
            "what next?",
            Some("Task HUL-94"),
            Some(issue.id),
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();
    let job: Uuid = sqlx::query_scalar(
        "select id from runner_jobs where kind = 'lumi' order by created_at desc limit 1",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    let claimed = RunnerJobService::new(db).claim(true).await.unwrap();
    assert_eq!(claimed.map(|job| job.id), Some(job));
    engine.complete_job(job, result, None).await.unwrap();
    let reply = LumiMessageService::new(db)
        .list(workspace)
        .await
        .unwrap()
        .into_iter()
        .rfind(|message| message.role != "user")
        .expect("a reply");
    let comment: String = sqlx::query_scalar(
        "select body from comments where issue_id = ? and author_id = 'lumi' order by created_at desc limit 1",
    )
    .bind(issue.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    (reply, comment)
}

fn proposal() -> Value {
    json!({"title": "Plan the next two", "items": [
        {"group": "Plan", "text": "Move HUL-93 to todo", "action": "plan_issue", "args": {"issue": "HUL-93"}}
    ]})
}

#[tokio::test]
async fn an_answer_read_as_text_is_stored_with_the_note_and_no_proposal() {
    let (db, engine, workspace) = workspace().await;
    let result =
        json!({"reply": "Plain words about **HUL-93**.", "proposal": proposal(), "format": "text"});

    let (reply, comment) = answer(&db, &engine, workspace, result).await;

    let expected = format!("Plain words about **HUL-93**.\n\n{NOTE}");
    assert_eq!(reply.body, expected);
    assert_eq!(reply.proposal, None, "a fallback never carries a proposal");
    assert_eq!(comment, expected, "the task comment says the same");
}

#[tokio::test]
async fn an_answer_read_as_an_object_is_stored_unchanged() {
    let (db, engine, workspace) = workspace().await;
    let result = json!({"reply": "Plan HUL-93 first.", "proposal": proposal(), "format": "object"});

    let (reply, _) = answer(&db, &engine, workspace, result).await;

    assert_eq!(reply.body, "Plan HUL-93 first.");
    let stored: Value =
        serde_json::from_str(reply.proposal.as_deref().expect("a proposal")).unwrap();
    assert_eq!(stored, proposal());
}

/// An older runner sends no `format`; its answer is read as an object.
#[tokio::test]
async fn an_answer_without_a_format_is_read_as_an_object() {
    let (db, engine, workspace) = workspace().await;
    let result = json!({"reply": "Plan HUL-93 first.", "proposal": proposal()});

    let (reply, _) = answer(&db, &engine, workspace, result).await;

    assert_eq!(reply.body, "Plan HUL-93 first.");
    assert!(reply.proposal.is_some());
}
