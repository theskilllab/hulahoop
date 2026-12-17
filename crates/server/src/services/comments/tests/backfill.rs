//! Answers written before the link was stored get it from the migration, by
//! the exact `Answer to "<question>":` prefix the server writes.

use super::task;
use crate::db::Db;
use crate::services::CommentService;
use serde_json::Value;
use sqlx::AssertSqlSafe;
use std::fs;
use uuid::Uuid;

/// The backfill statement of the migration that adds the link.
fn backfill_sql() -> String {
    let path = format!(
        "{}/migrations/0053_comment_answers.sql",
        env!("CARGO_MANIFEST_DIR")
    );
    let sql = fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let start = sql
        .find("update comments")
        .unwrap_or_else(|| panic!("{path} has no backfill `update comments`"));
    sql[start..].to_string()
}

/// A comment stored as it was before the link existed.
async fn old_comment(
    db: &Db,
    issue: Uuid,
    author_type: &str,
    body: &str,
    pinned: bool,
    at: &str,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, author_id, body, pinned, run_id, created_at) values (?,?,?,null,?,?,null,?)")
        .bind(id).bind(issue).bind(author_type).bind(body).bind(pinned).bind(at)
        .execute(&db.pool).await.unwrap();
    id
}

async fn answers(db: &Db, id: Uuid) -> Value {
    let comment = CommentService::new(db).get(id).await.unwrap();
    serde_json::to_value(comment).unwrap()["answers_comment_id"].clone()
}

#[tokio::test]
async fn the_backfill_links_an_old_answer_to_its_question() {
    let (db, issue) = task().await;
    let question = old_comment(
        &db,
        issue,
        "agent",
        "May the report drop weekends?",
        true,
        "2026-01-02T10:00:00+00:00",
    )
    .await;
    let answer = old_comment(
        &db,
        issue,
        "human",
        "Answer to \"May the report drop weekends?\":\n\nYes, drop them",
        false,
        "2026-01-02T11:00:00+00:00",
    )
    .await;
    let later = old_comment(
        &db,
        issue,
        "human",
        "Thanks, carry on",
        false,
        "2026-01-02T12:00:00+00:00",
    )
    .await;

    sqlx::query(AssertSqlSafe(backfill_sql()))
        .execute(&db.pool)
        .await
        .unwrap();

    assert_eq!(
        answers(&db, answer).await,
        Value::from(question.to_string())
    );
    assert_eq!(answers(&db, later).await, Value::Null);
    assert_eq!(answers(&db, question).await, Value::Null);
}

#[tokio::test]
async fn the_backfill_leaves_a_comment_that_matches_no_question_unlinked() {
    let (db, issue) = task().await;
    old_comment(
        &db,
        issue,
        "agent",
        "Which colour for the badge?",
        true,
        "2026-01-02T10:00:00+00:00",
    )
    .await;
    let stray = old_comment(
        &db,
        issue,
        "human",
        "Answer to \"something nobody asked\":\n\nblue",
        false,
        "2026-01-02T11:00:00+00:00",
    )
    .await;

    let sql = backfill_sql();
    sqlx::query(AssertSqlSafe(sql))
        .execute(&db.pool)
        .await
        .unwrap();

    assert_eq!(answers(&db, stray).await, Value::Null);
}
