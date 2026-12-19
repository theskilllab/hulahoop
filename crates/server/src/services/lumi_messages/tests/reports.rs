//! A routine's report: a Lumi message tagged with its routine and title.

use super::*;
use sea_orm::TransactionTrait;
use std::time::Duration;
use tokio::time;

fn report<'a>(workspace: Uuid, job: Uuid, routine: Uuid, title: &'a str) -> Report<'a> {
    Report {
        workspace,
        body: "Five tasks moved.",
        skipped: Some(r#"[{"what":"mark_task","why":"asked only"}]"#),
        job,
        routine,
        title,
    }
}

async fn tagged(db: &Db, id: Uuid) -> (Option<Uuid>, Option<String>) {
    sqlx::query_as("select routine_id, title from lumi_messages where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

/// A report stores its routine and title; a second for the same job is `None`.
#[tokio::test]
async fn a_report_is_stored_once_with_its_routine_and_title() {
    let (db, workspace) = workspace().await;
    let (job, routine) = (job(&db, workspace).await, Uuid::now_v7());
    let tx = db.orm.begin().await.unwrap();
    let first = report(workspace, job, routine, "Daily recap · 11 Dec");
    let stored = LumiMessageService::report_in(&tx, first).await.unwrap();
    let again = report(workspace, job, routine, "Daily recap · 11 Dec");
    let second = LumiMessageService::report_in(&tx, again).await.unwrap();
    tx.commit().await.unwrap();

    let id = stored.expect("the first report is stored");
    assert_eq!(second, None, "a job reports once");
    let message = LumiMessageService::new(&db).get(id).await.unwrap();
    assert_eq!(
        (message.role.as_str(), message.body.as_str()),
        ("lumi", "Five tasks moved.")
    );
    assert_eq!(message.job_id, Some(job));
    assert!(message.skipped.is_some_and(|s| s.contains("mark_task")));
    assert_eq!(
        tagged(&db, id).await,
        (Some(routine), Some("Daily recap · 11 Dec".to_string()))
    );
}

/// `reports_of` keeps the newest `limit` of that routine, oldest first.
#[tokio::test]
async fn reports_of_returns_the_newest_few_oldest_first() {
    let (db, workspace) = workspace().await;
    let (routine, other) = (Uuid::now_v7(), Uuid::now_v7());
    let titles = ["one", "two", "three", "four"];
    for (title, of) in titles.iter().zip([routine, routine, other, routine]) {
        let job = job(&db, workspace).await;
        let tx = db.orm.begin().await.unwrap();
        LumiMessageService::report_in(&tx, report(workspace, job, of, title))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        time::sleep(Duration::from_millis(5)).await;
    }
    let read = LumiMessageService::new(&db)
        .reports_of(routine, 2)
        .await
        .unwrap();
    let ids: Vec<_> = read.iter().map(|m| m.id).collect();
    let mut expected = Vec::new();
    for title in ["two", "four"] {
        let id: Uuid = sqlx::query_scalar("select id from lumi_messages where title = ?")
            .bind(title)
            .fetch_one(&db.pool)
            .await
            .unwrap();
        expected.push(id);
    }
    assert_eq!(ids, expected);
}
