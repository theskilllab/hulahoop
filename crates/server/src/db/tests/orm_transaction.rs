//! SeaORM on the server's own pool. A transaction belongs to one side: a
//! SeaORM transaction runs a statement from an area not yet moved through
//! SeaORM's raw interface, and both land or neither does. Ids stay the 16
//! bytes sqlx writes, whichever side wrote them.

use crate::db::{now_rfc3339, Db};
use crate::services::testing::TestDb;
use hulahoop_entity::comments;
use hulahoop_entity::prelude::Comments;
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DbBackend, EntityTrait, Statement, TransactionTrait,
};
use uuid::Uuid;

/// A database with one task to comment on.
async fn task() -> (TestDb, Uuid) {
    let (db, workspace) = TestDb::new("orm-transaction").await;
    let issue = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, created_at, updated_at) values (?, ?, 'ORM-1', 1, 'Before', ?, ?)")
        .bind(issue)
        .bind(workspace)
        .bind(&now)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    (db, issue)
}

fn new_comment(id: Uuid, issue: Uuid, body: &str) -> comments::ActiveModel {
    comments::ActiveModel {
        id: Set(id),
        issue_id: Set(issue),
        author_type: Set("human".to_string()),
        body: Set(body.to_string()),
        created_at: Set(now_rfc3339()),
        ..Default::default()
    }
}

/// The task's title renamed by a raw statement, as a moved caller runs a
/// statement from an area that has not moved yet.
fn rename(issue: Uuid, title: &str) -> Statement {
    Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "update issues set title = ? where id = ?",
        [title.into(), issue.into()],
    )
}

async fn title(db: &Db, issue: Uuid) -> String {
    sqlx::query_scalar("select title from issues where id = ?")
        .bind(issue)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

async fn stored(db: &Db, id: Uuid) -> bool {
    sqlx::query_scalar::<_, i64>("select count(*) from comments where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap()
        == 1
}

#[tokio::test]
async fn a_seaorm_write_and_a_raw_statement_roll_back_together() {
    let (db, issue) = task().await;
    let id = Uuid::now_v7();

    let tx = db.orm.begin().await.unwrap();
    new_comment(id, issue, "never kept")
        .insert(&tx)
        .await
        .unwrap();
    let renamed = tx.execute_raw(rename(issue, "Renamed")).await.unwrap();
    assert_eq!(
        renamed.rows_affected(),
        1,
        "the raw statement found the task by its id"
    );
    tx.rollback().await.unwrap();

    assert!(!stored(&db, id).await, "the comment was rolled back");
    assert_eq!(
        title(&db, issue).await,
        "Before",
        "the rename was rolled back"
    );
}

#[tokio::test]
async fn a_seaorm_write_and_a_raw_statement_commit_together() {
    let (db, issue) = task().await;
    let id = Uuid::now_v7();

    let tx = db.orm.begin().await.unwrap();
    new_comment(id, issue, "kept").insert(&tx).await.unwrap();
    tx.execute_raw(rename(issue, "Renamed")).await.unwrap();
    tx.commit().await.unwrap();

    assert!(stored(&db, id).await, "the comment was committed");
    assert_eq!(
        title(&db, issue).await,
        "Renamed",
        "the rename was committed"
    );
}

/// SeaORM takes the pool `Db::open` builds, with its options and hooks, rather
/// than one of its own: closing the server's pool closes SeaORM's.
#[tokio::test]
async fn seaorm_runs_on_the_pool_the_server_builds() {
    let (db, _) = task().await;
    assert!(!db.orm.get_sqlite_connection_pool().is_closed());
    db.pool.close().await;
    assert!(
        db.orm.get_sqlite_connection_pool().is_closed(),
        "SeaORM holds a pool of its own"
    );
}

/// The foreign keys `Db::open` turns on hold for SeaORM writes too.
#[tokio::test]
async fn a_seaorm_write_keeps_the_foreign_keys_the_pool_enforces() {
    let (db, _) = task().await;
    let orphan = new_comment(Uuid::now_v7(), Uuid::now_v7(), "no such task")
        .insert(&db.orm)
        .await;
    assert!(orphan.is_err(), "a comment on a missing task was stored");
}

#[tokio::test]
async fn a_row_written_by_sqlx_reads_back_through_the_entity() {
    let (db, issue) = task().await;
    let id = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, author_id, body, created_at) values (?, ?, 'human', 'reza', 'from sqlx', ?)")
        .bind(id)
        .bind(issue)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();

    let row = Comments::find_by_id(id)
        .one(&db.orm)
        .await
        .unwrap()
        .expect("the entity finds a row sqlx wrote by its Uuid");
    assert_eq!(row.id, id);
    assert_eq!(row.issue_id, issue);
    assert_eq!(
        row.author_id.as_deref(),
        Some("reza"),
        "author_id is real text"
    );
    assert_eq!(row.body, "from sqlx");
    assert_eq!(row.pinned, 0);
}

#[tokio::test]
async fn a_row_inserted_through_the_entity_stores_its_ids_as_16_bytes() {
    let (db, issue) = task().await;
    let id = Uuid::now_v7();
    new_comment(id, issue, "from seaorm")
        .insert(&db.orm)
        .await
        .unwrap();

    let (kind, length, issue_kind): (String, i64, String) = sqlx::query_as(
        "select typeof(id), length(id), typeof(issue_id) from comments where body = 'from seaorm'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!((kind.as_str(), length), ("blob", 16));
    assert_eq!(issue_kind, "blob");

    let found: Uuid = sqlx::query_scalar("select id from comments where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .expect("sqlx finds a row SeaORM wrote by its Uuid");
    assert_eq!(found, id);
}
