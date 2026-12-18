//! A task read through the entity and converted is the task sqlx reads.

use super::*;
use hulahoop_entity::issues;
use sea_orm::EntityTrait;
use serde_json::Value;

/// Fills every nullable column the conversion carries over, the foreign keys
/// that need no run included.
async fn fill(db: &Db, id: Uuid, repo: Uuid) {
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
}

/// The task as sqlx reads it and as the entity plus the conversion reads it.
async fn both_ways(db: &Db, id: Uuid) -> (Value, Value) {
    let old: Issue = sqlx::query_as("select * from issues where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let row = issues::Entity::find_by_id(id)
        .one(&db.orm)
        .await
        .unwrap()
        .expect("the task is there");
    let new = Issue::try_from(row).unwrap();
    (
        serde_json::to_value(old).unwrap(),
        serde_json::to_value(new).unwrap(),
    )
}

#[tokio::test]
async fn a_task_with_every_column_filled_converts_as_sqlx_reads_it() {
    let (db, workspace, repo) = repository().await;
    let id = task(&db, workspace, Some(repo), 1, "in_review").await;
    fill(&db, id, repo).await;

    let (old, new) = both_ways(&db, id).await;
    assert_eq!(new, old);
    assert_eq!(new["ready"], Value::Bool(true));
    assert_eq!(new["pr_number"], Value::from(7));
}

#[tokio::test]
async fn a_bare_task_converts_as_sqlx_reads_it() {
    let (db, workspace, _) = repository().await;
    let id = task(&db, workspace, None, 2, "backlog").await;

    let (old, new) = both_ways(&db, id).await;
    assert_eq!(new, old);
    assert_eq!(new["merged_at"], Value::Null);
    assert_eq!(new["ready"], Value::Bool(false));
}
