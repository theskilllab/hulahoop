//! What the push watcher reads: each fact the Inbox rule decides on comes
//! from the row it belongs to.

use super::*;
use crate::services::issues::Waits;

async fn set(db: &Db, sql: &'static str, id: Uuid, value: Option<Uuid>) {
    sqlx::query(sql)
        .bind(value)
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn waiting_in_reads_the_pin_the_parent_and_lumis_question() {
    let (db, workspace, _) = repository().await;
    let blocked = task(&db, workspace, None, 1, "blocked").await;
    let parent = task(&db, workspace, None, 2, "blocked").await;
    let asked = task(&db, workspace, None, 3, "todo").await;
    let asked_done = task(&db, workspace, None, 4, "done").await;
    task(&db, workspace, None, 5, "in_progress").await;
    let child = task(&db, workspace, None, 6, "blocked").await;
    let comment = |id| NewComment {
        issue_id: id,
        author_type: "agent",
        author_id: None,
        body: "Which one?",
        pinned: true,
        run_id: None,
        answers: None,
        replies: None,
    };
    let pin = CommentService::new(&db)
        .add(comment(blocked))
        .await
        .unwrap();
    let pin_sql = "update issues set pinned_comment_id = ?, status_before_blocked = 'in_progress' where id = ?";
    set(&db, pin_sql, blocked, Some(pin)).await;
    let lumi_sql = "update issues set lumi_question_id = ? where id = ?";
    set(&db, lumi_sql, asked, Some(pin)).await;
    set(&db, lumi_sql, asked_done, Some(pin)).await;
    IssueLinkService::new(&db)
        .place_under(child, parent, &now_rfc3339())
        .await
        .unwrap();

    let mut waiting = IssueService::new(&db).waiting_in(workspace).await.unwrap();
    waiting.sort_by_key(|waits| waits.id);
    let waits = |id, status: &str, own: bool, is_parent, lumi_asks| Waits {
        id,
        status: status.into(),
        left_a_status: own,
        pinned: own,
        pinned_author: own.then(|| "agent".to_string()),
        is_parent,
        lumi_asks,
    };
    assert_eq!(
        waiting,
        [
            waits(blocked, "blocked", true, false, false),
            waits(parent, "blocked", false, true, false),
            waits(asked, "todo", false, false, true),
            waits(child, "blocked", false, false, false),
        ]
    );
    assert!(IssueService::new(&db)
        .waiting_in(Uuid::now_v7())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn unfinished_ids_leave_out_done_and_cancelled() {
    let (db, workspace, _) = repository().await;
    let open = task(&db, workspace, None, 1, "backlog").await;
    let review = task(&db, workspace, None, 2, "in_review").await;
    task(&db, workspace, None, 3, "done").await;
    task(&db, workspace, None, 4, "cancelled").await;
    let ids = IssueService::new(&db)
        .unfinished_ids(workspace)
        .await
        .unwrap();
    assert_eq!(ids, [open, review].into_iter().collect());
}

#[tokio::test]
async fn statuses_of_names_each_task_that_exists() {
    let (db, workspace, _) = repository().await;
    let done = task(&db, workspace, None, 1, "done").await;
    let issues = IssueService::new(&db);
    assert!(issues.statuses_of(&[]).await.unwrap().is_empty());
    let statuses = issues.statuses_of(&[done, Uuid::now_v7()]).await.unwrap();
    assert_eq!(statuses, [(done, "done".to_string())].into_iter().collect());
}
