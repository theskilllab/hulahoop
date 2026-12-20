//! A task read through the entity and converted carries every stored value.

use super::*;
use chrono::{DateTime, Utc};
use hulahoop_entity::issues;
use sea_orm::EntityTrait;
use serde_json::{json, Value};

/// Fills every nullable column the conversion carries over, the foreign keys
/// that need no run included. The comment it writes for the comment keys.
async fn fill(db: &Db, id: Uuid, repo: Uuid) -> Uuid {
    let comment = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'human', 'hello', '2026-12-01T09:00:00+00:00')")
        .bind(comment).bind(id).execute(&db.pool).await.unwrap();
    sqlx::query(
        "update issues set
           project_id = (select project_id from repos where id = ?2),
           onboards_repo_id = ?2, pinned_comment_id = ?3, lumi_question_id = ?3,
           status_before_blocked = 'todo', run_cap_cleared_at = '2026-12-02T08:00:00+00:00',
           attempt = 3, run_count = 4, turn_queue = '[\"a\"]', turn_served = '[\"b\"]',
           turns_used = 2, turn_returns = '[\"a>b\"]', merge_revision = 'abc123',
           merged_at = '2026-12-03T07:30:00.123456+00:00',
           pr_url = 'https://github.com/example/thing/pull/7', pr_number = 7,
           pr_branch = 'tsk-1', branch_name = 'feat/tsk-1', pr_title = 'A title',
           pr_description = 'A description', abandon_reason = 'gone',
           due_date = '2026-12-24', assignee_type = 'agent', assignee_id = 'someone',
           ready = 1, line_entered_at = '2026-12-01T09:30:00+00:00',
           merge_checked_at = '2026-12-03T07:31:00+00:00',
           let_through_at = '2026-12-03T07:32:00+00:00'
         where id = ?1",
    )
    .bind(id)
    .bind(repo)
    .bind(comment)
    .execute(&db.pool)
    .await
    .unwrap();
    comment
}

/// The task as the entity plus the conversion reads it, serialised.
async fn converted(db: &Db, id: Uuid) -> Value {
    let row = issues::Entity::find_by_id(id)
        .one(&db.orm)
        .await
        .unwrap()
        .expect("the task is there");
    serde_json::to_value(Issue::try_from(row).unwrap()).unwrap()
}

/// A stored moment as the conversion serialises it.
fn at(stored: &str) -> Value {
    json!(DateTime::parse_from_rfc3339(stored)
        .unwrap()
        .with_timezone(&Utc))
}

#[tokio::test]
async fn a_task_with_every_column_filled_converts_every_value() {
    let (db, workspace, repo) = repository().await;
    let id = task(&db, workspace, Some(repo), 1, "in_review").await;
    let comment = fill(&db, id, repo).await;
    let project = RepoService::new(&db).get(repo).await.unwrap().project_id;

    let task = converted(&db, id).await;
    let expected = [
        ("project_id", json!(project)),
        ("repo_id", json!(repo)),
        ("onboards_repo_id", json!(repo)),
        ("pinned_comment_id", json!(comment)),
        ("lumi_question_id", json!(comment)),
        ("status_before_blocked", json!("todo")),
        ("run_cap_cleared_at", at("2026-12-02T08:00:00+00:00")),
        ("attempt", json!(3)),
        ("run_count", json!(4)),
        ("turn_queue", json!("[\"a\"]")),
        ("turn_served", json!("[\"b\"]")),
        ("turns_used", json!(2)),
        ("turn_returns", json!("[\"a>b\"]")),
        ("merge_revision", json!("abc123")),
        ("merged_at", at("2026-12-03T07:30:00.123456+00:00")),
        ("pr_url", json!("https://github.com/example/thing/pull/7")),
        ("pr_branch", json!("tsk-1")),
        ("branch_name", json!("feat/tsk-1")),
        ("pr_title", json!("A title")),
        ("pr_description", json!("A description")),
        ("abandon_reason", json!("gone")),
        ("due_date", json!("2026-12-24")),
        ("assignee_type", json!("agent")),
        ("assignee_id", json!("someone")),
        ("line_entered_at", json!("2026-12-01T09:30:00+00:00")),
    ];
    for (field, value) in expected {
        assert_eq!(task[field], value, "{field}");
    }
    assert_eq!(task["ready"], Value::Bool(true));
    assert_eq!(task["pr_number"], Value::from(7));
}

#[tokio::test]
async fn a_bare_task_converts_with_its_defaults() {
    let (db, workspace, _) = repository().await;
    let id = task(&db, workspace, None, 2, "backlog").await;

    let task = converted(&db, id).await;
    assert_eq!(task["merged_at"], Value::Null);
    assert_eq!(task["ready"], Value::Bool(false));
    for field in [
        "project_id",
        "repo_id",
        "pinned_comment_id",
        "run_cap_cleared_at",
        "current_run_id",
        "merge_revision",
        "pr_url",
        "pr_number",
        "pr_branch",
        "abandon_reason",
        "due_date",
        "onboards_repo_id",
        "lumi_question_id",
        "line_entered_at",
    ] {
        assert_eq!(task[field], Value::Null, "{field}");
    }
    for field in ["attempt", "run_count", "turns_used"] {
        assert_eq!(task[field], json!(0), "{field}");
    }
}
