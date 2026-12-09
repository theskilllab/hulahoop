//! `IssueService::finish`: the status and the merge record are one write, so
//! a task is never Done without its merge, nor recorded and left where it was.

use super::*;

async fn row(db: &Db, id: Uuid) -> (String, Option<String>, Option<String>, Option<String>) {
    sqlx::query_as(
        "select status, merged_at, merge_revision, status_before_blocked from issues where id = ?",
    )
    .bind(id)
    .fetch_one(&db.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn finish_writes_the_status_and_the_merge_together() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, Some(repo), 1, "blocked").await;
    sqlx::query("update issues set status_before_blocked = 'in_review' where id = ?")
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();

    let changed = issues
        .finish(id, Some("feedfacecafe"), "2026-01-03T00:00:00Z")
        .await
        .unwrap();
    assert!(changed);
    assert_eq!(
        row(&db, id).await,
        (
            "done".to_string(),
            Some("2026-01-03T00:00:00Z".to_string()),
            Some("feedfacecafe".to_string()),
            None
        )
    );
}

#[tokio::test]
async fn finish_changes_nothing_on_a_finished_task() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let done = task(&db, workspace, Some(repo), 1, "in_review").await;
    let cancelled = task(&db, workspace, Some(repo), 2, "cancelled").await;
    assert!(issues
        .finish(done, Some("first"), "2026-01-03T00:00:00Z")
        .await
        .unwrap());

    assert!(!issues
        .finish(done, Some("second"), "2026-02-03T00:00:00Z")
        .await
        .unwrap());
    assert_eq!(row(&db, done).await.2.as_deref(), Some("first"));
    assert!(!issues
        .finish(cancelled, None, "2026-01-03T00:00:00Z")
        .await
        .unwrap());
    let (status, merged_at, _, _) = row(&db, cancelled).await;
    assert_eq!((status.as_str(), merged_at), ("cancelled", None));
}

#[tokio::test]
async fn finish_without_a_revision_keeps_the_one_recorded() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "in_review").await;
    sqlx::query("update issues set merge_revision = 'landed' where id = ?")
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();

    assert!(issues
        .finish(id, None, "2026-01-03T00:00:00Z")
        .await
        .unwrap());
    let (status, merged_at, revision, _) = row(&db, id).await;
    assert_eq!(status, "done");
    assert_eq!(merged_at.as_deref(), Some("2026-01-03T00:00:00Z"));
    assert_eq!(revision.as_deref(), Some("landed"));
}
