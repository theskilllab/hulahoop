//! `latest` keeps a workspace's newest `limit` messages, oldest first.

use super::*;
use std::time::Duration;
use tokio::time;

#[tokio::test]
async fn latest_returns_the_newest_few_oldest_first() {
    let (db, workspace) = workspace().await;
    let messages = LumiMessageService::new(&db);
    let asker = db.local_user_id().await.unwrap();
    let mut asked = Vec::new();
    for body in ["one", "two", "three", "four"] {
        let job = job(&db, workspace).await;
        asked.push(
            messages
                .ask(workspace, body, None, asker, job)
                .await
                .unwrap(),
        );
        time::sleep(Duration::from_millis(5)).await;
    }

    let read = messages.latest(workspace, 2).await.unwrap();
    let ids: Vec<Uuid> = read.iter().map(|m| m.id).collect();
    assert_eq!(ids, asked[2..], "the newest two, oldest first");
    let bodies: Vec<&str> = read.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["three", "four"]);
    assert_eq!(
        messages.latest(workspace, 10).await.unwrap().len(),
        4,
        "a limit past the count reads them all"
    );
}
