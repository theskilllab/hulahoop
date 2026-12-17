//! The answer to a pinned question is the newest comment that says it answers
//! it, whatever a person wrote after it.

use super::{say, task};
use crate::db::Db;
use crate::services::comments::NewComment;
use crate::services::CommentService;
use uuid::Uuid;

async fn answer(db: &Db, issue_id: Uuid, question: Uuid, body: &str) -> Uuid {
    CommentService::new(db)
        .add(NewComment {
            issue_id,
            author_type: "human",
            author_id: None,
            body,
            pinned: false,
            run_id: None,
            answers: Some(question),
            replies: None,
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn the_newest_answer_is_read_with_its_mentions() {
    let (db, issue) = task().await;
    let question = say(
        &db,
        issue,
        "agent",
        None,
        "May the export skip archived rows?",
    )
    .await;
    answer(&db, issue, question, "Not yet.").await;
    let newest = answer(&db, issue, question, "Yes. @Architect note it.").await;
    let mentions =
        r#"[{"type":"agent","id":"0192f0aa-0000-7000-8000-000000000001","name":"Architect"}]"#;
    CommentService::new(&db)
        .set_mentions(newest, mentions)
        .await
        .unwrap();
    say(&db, issue, "human", None, "Unrelated remark").await;

    let found = CommentService::new(&db)
        .answer_to(question)
        .await
        .unwrap()
        .expect("an answer");
    assert_eq!(found.body, "Yes. @Architect note it.");
    assert_eq!(found.mentions, mentions);
}

#[tokio::test]
async fn a_question_nobody_answered_has_no_answer() {
    let (db, issue) = task().await;
    let question = say(
        &db,
        issue,
        "agent",
        None,
        "May the export skip archived rows?",
    )
    .await;
    say(&db, issue, "human", None, "Unrelated remark").await;

    let found = CommentService::new(&db).answer_to(question).await.unwrap();
    assert!(found.is_none());
}
