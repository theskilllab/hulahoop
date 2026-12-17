//! A write made through SeaORM goes over the same pooled connections, and so
//! the same SQLite hooks, as one made through sqlx: watchers hear it alike.

use super::Change;
use crate::db::{now_rfc3339, Db};
use crate::services::testing::TestDb;
use hulahoop_entity::comments;
use sea_orm::ActiveModelTrait;
use sea_orm::ActiveValue::Set;
use std::sync::Arc;
use tokio::sync::broadcast;
use uuid::Uuid;

async fn issue(db: &Db, workspace: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, issue_key, title, created_at, updated_at) values (?, ?, 'ORM-1', 'A task', ?, ?)")
        .bind(id)
        .bind(workspace)
        .bind(&now)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

/// Everything published for the writes made so far, once the hub says so.
async fn heard(db: &Db, events: &mut broadcast::Receiver<Arc<Change>>) -> Vec<Change> {
    db.changes.settled().await;
    let mut seen = Vec::new();
    while let Ok(change) = events.try_recv() {
        seen.push((*change).clone());
    }
    seen
}

#[tokio::test]
async fn a_seaorm_write_is_announced_as_the_same_write_through_sqlx() {
    let (db, workspace) = TestDb::new("changes-orm").await;
    let task = issue(&db, workspace).await;
    db.changes.settled().await;
    let mut events = db.changes.subscribe();

    sqlx::query("insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'human', 'through sqlx', ?)")
        .bind(Uuid::now_v7())
        .bind(task)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    let through_sqlx = heard(&db, &mut events).await;

    comments::ActiveModel {
        id: Set(Uuid::now_v7()),
        issue_id: Set(task),
        author_type: Set("human".to_string()),
        body: Set("through seaorm".to_string()),
        created_at: Set(now_rfc3339()),
        ..Default::default()
    }
    .insert(&db.orm)
    .await
    .unwrap();
    let through_seaorm = heard(&db, &mut events).await;

    assert_eq!(through_sqlx.len(), 1, "{through_sqlx:?}");
    assert_eq!(through_sqlx[0].workspace_id, Some(workspace));
    assert_eq!(through_sqlx[0].tables, vec!["comments"]);
    assert_eq!(through_sqlx[0].issue_ids, vec![task]);
    assert_eq!(
        through_seaorm, through_sqlx,
        "SeaORM's write was not announced alike"
    );
}
