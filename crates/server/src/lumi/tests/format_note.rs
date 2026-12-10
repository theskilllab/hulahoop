//! What is stored when the runner reports how it read Lumi's answer. An
//! answer that was not in the expected format is shown as written, with a
//! note saying so. An answer object's chips and skipped entries are stored as
//! JSON text; a proposal is never stored.
use super::named_tasks::workspace;
use crate::engine::Engine;
use crate::model::LumiMessage;
use crate::services::testing::TestDb;
use crate::services::{IssueService, LumiMessageService, RunnerJobService};
use serde_json::{json, Value};
use uuid::Uuid;

const NOTE: &str = "_Lumi's answer was not in the expected format, so it is shown as written._";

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

fn lists() -> (Value, Value) {
    (
        json!(["Start HUL-93", "Plan HUL-94"]),
        json!([{"task": "HUL-93", "reason": "It waits on a review."}]),
    )
}

fn stored(text: Option<&str>) -> Option<Value> {
    text.map(|text| serde_json::from_str(text).expect("JSON text"))
}

#[tokio::test]
async fn an_answer_read_as_text_is_stored_with_the_note_and_no_lists() {
    let (db, engine, workspace) = workspace().await;
    let (chips, skipped) = lists();
    let result = json!({"reply": "Plain words about **HUL-93**.", "proposal": proposal(),
        "chips": chips, "skipped": skipped, "format": "text"});

    let (reply, comment) = answer(&db, &engine, workspace, result).await;

    let expected = format!("Plain words about **HUL-93**.\n\n{NOTE}");
    assert_eq!(reply.body, expected);
    assert_eq!(reply.proposal, None, "a fallback never carries a proposal");
    assert_eq!((reply.chips, reply.skipped), (None, None), "nor lists");
    assert_eq!(comment, expected, "the task comment says the same");
}

#[tokio::test]
async fn an_answer_read_as_an_object_stores_its_lists_and_no_proposal() {
    let (db, engine, workspace) = workspace().await;
    let (chips, skipped) = lists();
    let result = json!({"reply": "Plan HUL-93 first.", "proposal": proposal(),
        "chips": chips, "skipped": skipped, "format": "object"});

    let (reply, comment) = answer(&db, &engine, workspace, result).await;

    assert_eq!(reply.body, "Plan HUL-93 first.");
    assert_eq!(reply.proposal, None, "a proposal is no longer stored");
    assert_eq!(reply.proposal_state, None);
    assert_eq!(stored(reply.chips.as_deref()), Some(chips));
    assert_eq!(stored(reply.skipped.as_deref()), Some(skipped));
    assert_eq!(
        comment, "Plan HUL-93 first.",
        "no line about proposed changes"
    );
}

/// Empty lists are stored as null; a reply with only a list is not "nothing".
#[tokio::test]
async fn empty_lists_are_null_and_a_list_alone_is_an_answer() {
    let (db, engine, workspace) = workspace().await;
    let result =
        json!({"reply": "Plan HUL-93 first.", "chips": [], "skipped": [], "format": "object"});
    let (reply, _) = answer(&db, &engine, workspace, result).await;
    assert_eq!((reply.chips, reply.skipped), (None, None));

    let (chips, _) = lists();
    let result = json!({"reply": "", "chips": chips, "format": "object"});
    let (reply, _) = answer(&db, &engine, workspace, result).await;
    assert_ne!(reply.body, "Lumi answered with nothing.");
    assert_eq!(stored(reply.chips.as_deref()), Some(chips));

    let result = json!({"reply": "", "format": "object"});
    let (reply, _) = answer(&db, &engine, workspace, result).await;
    assert_eq!(reply.body, "Lumi answered with nothing.");
}

/// An older runner sends no `format`, and a proposal; it is read as an
/// object and the proposal is ignored.
#[tokio::test]
async fn an_answer_without_a_format_is_read_as_an_object() {
    let (db, engine, workspace) = workspace().await;
    let result = json!({"reply": "Plan HUL-93 first.", "proposal": proposal()});

    let (reply, _) = answer(&db, &engine, workspace, result).await;

    assert_eq!(reply.body, "Plan HUL-93 first.");
    assert_eq!(reply.proposal, None);
    assert_eq!((reply.chips, reply.skipped), (None, None));
}
