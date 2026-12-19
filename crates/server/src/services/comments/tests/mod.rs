use super::*;
use crate::services::testing::TestDb;
use sea_orm::TransactionTrait;
use std::time::Duration;
use tokio::time::sleep;

/// An empty database with one task to comment on.
async fn task() -> (TestDb, Uuid) {
    let (db, workspace) = TestDb::new("comments").await;
    let issue = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'CMT-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    (db, issue)
}

async fn say(
    db: &Db,
    issue_id: Uuid,
    author_type: &str,
    author_id: Option<&str>,
    body: &str,
) -> Uuid {
    CommentService::new(db)
        .add(NewComment {
            issue_id,
            author_type,
            author_id,
            body,
            pinned: false,
            run_id: None,
            answers: None,
            replies: None,
        })
        .await
        .unwrap()
}

fn bodies(said: &[Said]) -> Vec<&str> {
    said.iter().map(|comment| comment.body.as_str()).collect()
}

#[tokio::test]
async fn a_thread_reads_in_either_order() {
    let (db, issue) = task().await;
    for body in ["one", "two", "three"] {
        say(&db, issue, "human", None, body).await;
    }
    let oldest: Vec<String> = CommentService::new(&db)
        .thread(issue, false)
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.body)
        .collect();
    let newest: Vec<String> = CommentService::new(&db)
        .thread(issue, true)
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.body)
        .collect();
    assert_eq!(oldest, ["one", "two", "three"]);
    assert_eq!(newest, ["three", "two", "one"]);
}

#[tokio::test]
async fn since_returns_only_what_came_after() {
    let (db, issue) = task().await;
    let first = say(&db, issue, "human", None, "one").await;
    // `since` compares times to the millisecond, as SQLite's date functions
    // do, so the next comment has to be later than that to count as after.
    sleep(Duration::from_millis(20)).await;
    say(&db, issue, "agent", None, "two").await;
    say(&db, issue, "server", None, "three").await;

    assert_eq!(
        bodies(&CommentService::new(&db).since(issue, None).await.unwrap()),
        ["one", "two", "three"]
    );
    let after = CommentService::new(&db).created_at(first).await.unwrap();
    assert_eq!(
        bodies(
            &CommentService::new(&db)
                .since(issue, Some(&after))
                .await
                .unwrap()
        ),
        ["two", "three"]
    );
}

#[tokio::test]
async fn a_turn_is_handed_what_people_and_lumi_wrote_newest_first() {
    let (db, issue) = task().await;
    say(&db, issue, "human", None, "a person").await;
    say(&db, issue, "agent", None, "an agent").await;
    say(&db, issue, "server", None, "the server").await;
    say(&db, issue, "server", Some("lumi"), "lumi").await;
    say(&db, issue, "human", None, "a person again").await;

    let all = CommentService::new(&db)
        .from_people_since(issue, None, 10)
        .await
        .unwrap();
    assert_eq!(bodies(&all), ["a person again", "lumi", "a person"]);
    let capped = CommentService::new(&db)
        .from_people_since(issue, None, 2)
        .await
        .unwrap();
    assert_eq!(bodies(&capped), ["a person again", "lumi"]);
    assert_eq!(
        CommentService::new(&db)
            .latest_from_a_person(issue)
            .await
            .unwrap()
            .as_deref(),
        Some("a person again")
    );
}

#[tokio::test]
async fn latest_is_the_tail_of_the_thread_oldest_first() {
    let (db, issue) = task().await;
    for body in ["one", "two", "three"] {
        say(&db, issue, "human", None, body).await;
    }
    assert_eq!(
        bodies(&CommentService::new(&db).latest(issue, 2).await.unwrap()),
        ["two", "three"]
    );
}

#[tokio::test]
async fn the_server_can_tell_what_it_already_said() {
    let (db, issue) = task().await;
    say(&db, issue, "human", None, "Opened pull request #7 by hand").await;
    say(&db, issue, "server", None, "the turn limit was reached").await;

    assert!(CommentService::new(&db)
        .server_said(issue, "the turn limit was reached")
        .await
        .unwrap());
    assert!(
        !CommentService::new(&db)
            .server_said(issue, "Opened pull request #7 by hand")
            .await
            .unwrap(),
        "a person said that"
    );
    assert!(CommentService::new(&db)
        .any_starts_with(issue, "Opened pull request #7")
        .await
        .unwrap());
    assert!(!CommentService::new(&db)
        .any_starts_with(issue, "Opened pull request #8")
        .await
        .unwrap());
}

#[tokio::test]
async fn a_comment_added_in_a_transaction_goes_with_it() {
    let (db, issue) = task().await;
    let tx = db.orm.begin().await.unwrap();
    let id = CommentService::add_in(
        &tx,
        NewComment {
            issue_id: issue,
            author_type: "server",
            author_id: Some("lumi"),
            body: "kept only if the transaction is",
            pinned: false,
            run_id: None,
            answers: None,
            replies: None,
        },
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    assert!(CommentService::new(&db).find(id).await.unwrap().is_none());
}

#[tokio::test]
async fn mentions_are_stored_as_given() {
    let (db, issue) = task().await;
    let id = say(&db, issue, "human", None, "@Developer look").await;
    CommentService::new(&db)
        .set_mentions(id, r#"[{"type":"agent","id":"x","name":"Developer"}]"#)
        .await
        .unwrap();
    assert!(CommentService::new(&db)
        .get(id)
        .await
        .unwrap()
        .mentions
        .contains("Developer"));
    assert!(CommentService::new(&db).get(Uuid::now_v7()).await.is_err());
}

mod answer_to;
mod backfill;
