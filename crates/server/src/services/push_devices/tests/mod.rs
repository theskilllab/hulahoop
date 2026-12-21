use super::*;
use crate::services::testing::TestDb;
use crate::services::{MemberService, SessionService};

fn device<'a>(session: &'a str, user: Uuid, workspace: Uuid) -> NewDevice<'a> {
    NewDevice {
        session_hash: session,
        user_id: user,
        workspace_id: workspace,
        platform: "apple",
        token: "aa01",
        environment: None,
        sound: true,
    }
}

async fn second_workspace(db: &Db) -> Uuid {
    let other = Uuid::now_v7();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?, 'Other', 'other', 'OTH', ?)")
        .bind(other)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    other
}

#[tokio::test]
async fn registering_a_known_token_moves_it_to_the_new_session_and_workspace() {
    let (db, workspace) = TestDb::new("push-devices-upsert").await;
    let owner = db.local_user_id().await.unwrap();
    let other = second_workspace(&db).await;
    MemberService::new(&db)
        .add_owner(other, owner)
        .await
        .unwrap();
    let sessions = SessionService::new(&db);
    sessions.create("hash-a", owner, i64::MAX).await.unwrap();
    sessions.create("hash-b", owner, i64::MAX).await.unwrap();
    let devices = PushDeviceService::new(&db);
    devices
        .register(device("hash-a", owner, workspace))
        .await
        .unwrap();
    devices
        .register(device("hash-b", owner, other))
        .await
        .unwrap();

    assert!(devices.of_workspace(workspace).await.unwrap().is_empty());
    assert_eq!(devices.of_workspace(other).await.unwrap().len(), 1);
    assert_eq!(devices.workspaces().await.unwrap(), [other]);
    sessions.end("hash-a").await.unwrap();
    assert_eq!(
        devices.workspaces().await.unwrap(),
        [other],
        "the old session is no longer its"
    );
    sessions.end("hash-b").await.unwrap();
    assert!(
        devices.workspaces().await.unwrap().is_empty(),
        "the session's end forgets it"
    );
}

#[tokio::test]
async fn a_device_of_a_person_no_longer_a_member_is_left_out() {
    let (db, workspace) = TestDb::new("push-devices-member").await;
    let owner = db.local_user_id().await.unwrap();
    let other = second_workspace(&db).await;
    SessionService::new(&db)
        .create("hash", owner, i64::MAX)
        .await
        .unwrap();
    let devices = PushDeviceService::new(&db);
    devices
        .register(device("hash", owner, other))
        .await
        .unwrap();
    assert!(devices.of_workspace(other).await.unwrap().is_empty());
    assert!(devices.of_workspace(workspace).await.unwrap().is_empty());

    let mut mine = device("hash", owner, workspace);
    mine.token = "bb02";
    devices.register(mine).await.unwrap();
    let heard = devices.of_workspace(workspace).await.unwrap();
    assert_eq!(heard.len(), 1);
    devices.forget(heard[0].id).await.unwrap();
    assert!(devices.of_workspace(workspace).await.unwrap().is_empty());
}
