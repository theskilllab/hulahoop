use super::*;
use crate::db::now_rfc3339;
use crate::services::testing::TestDb;

/// A second person on the server, in no workspace yet.
async fn person(db: &Db, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into users (id, name, email, password_hash, created_at) values (?, ?, ?, null, ?)",
    )
    .bind(id)
    .bind(name)
    .bind(format!("{}@example.test", name.to_lowercase()))
    .bind(now_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    id
}

async fn join(db: &Db, workspace: Uuid, user: Uuid, role: &str) {
    let mut tx = db.pool.begin().await.unwrap();
    MemberService::join_in(&mut tx, workspace, user, role)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn the_last_owner_cannot_be_demoted_or_removed() {
    let (db, workspace) = TestDb::new("members-owner").await;
    let members = MemberService::new(&db);
    let first = db.local_user_id().await.unwrap();
    assert_eq!(
        members.role(workspace, first).await.unwrap().as_deref(),
        Some("owner")
    );

    assert!(!members.set_role(workspace, first, "member").await.unwrap());
    assert!(!members.remove(workspace, first).await.unwrap());
    assert_eq!(
        members.role(workspace, first).await.unwrap().as_deref(),
        Some("owner")
    );
    // Making an owner an owner again is not refused.
    assert!(members.set_role(workspace, first, "owner").await.unwrap());
}

#[tokio::test]
async fn with_a_second_owner_the_first_can_step_down_and_leave() {
    let (db, workspace) = TestDb::new("members-two").await;
    let members = MemberService::new(&db);
    let first = db.local_user_id().await.unwrap();
    let second = person(&db, "Amy").await;
    join(&db, workspace, second, "owner").await;

    assert!(members.set_role(workspace, first, "member").await.unwrap());
    assert_eq!(
        members.role(workspace, first).await.unwrap().as_deref(),
        Some("member")
    );
    // Now the second is the last owner.
    assert!(!members.set_role(workspace, second, "member").await.unwrap());
    assert!(members.remove(workspace, first).await.unwrap());
    assert!(!members.is_member(workspace, first).await.unwrap());
    assert_eq!(members.role(workspace, first).await.unwrap(), None);
}

#[tokio::test]
async fn joining_promotes_and_never_lowers_a_role() {
    let (db, workspace) = TestDb::new("members-join").await;
    let members = MemberService::new(&db);
    let amy = person(&db, "Amy").await;
    assert!(!members.is_member(workspace, amy).await.unwrap());

    join(&db, workspace, amy, "member").await;
    assert_eq!(
        members.role(workspace, amy).await.unwrap().as_deref(),
        Some("member")
    );
    join(&db, workspace, amy, "owner").await;
    assert_eq!(
        members.role(workspace, amy).await.unwrap().as_deref(),
        Some("owner")
    );
    join(&db, workspace, amy, "member").await;
    assert_eq!(
        members.role(workspace, amy).await.unwrap().as_deref(),
        Some("owner"),
        "not lowered"
    );
}

#[tokio::test]
async fn someone_who_is_not_a_member_cannot_be_changed_and_is_not_listed() {
    let (db, workspace) = TestDb::new("members-outside").await;
    let members = MemberService::new(&db);
    let outsider = person(&db, "Zed").await;
    let amy = person(&db, "Amy").await;
    join(&db, workspace, amy, "member").await;

    assert!(!members
        .set_role(workspace, outsider, "owner")
        .await
        .unwrap());
    assert!(!members.remove(workspace, outsider).await.unwrap());
    let listed: Vec<Uuid> = members
        .list(workspace)
        .await
        .unwrap()
        .iter()
        .map(|m| m.user_id)
        .collect();
    assert!(listed.contains(&amy));
    assert!(!listed.contains(&outsider));

    // `add_owner` brings someone in, and leaves a member's role alone.
    members.add_owner(workspace, outsider).await.unwrap();
    members.add_owner(workspace, amy).await.unwrap();
    assert_eq!(
        members.role(workspace, outsider).await.unwrap().as_deref(),
        Some("owner")
    );
    assert_eq!(
        members.role(workspace, amy).await.unwrap().as_deref(),
        Some("member")
    );
}

#[tokio::test]
async fn membership_can_be_asked_on_a_connection_the_caller_holds() {
    let (db, workspace) = TestDb::new("members").await;
    let member: Uuid =
        sqlx::query_scalar("select user_id from workspace_members where workspace_id = ? limit 1")
            .bind(workspace)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let mut connection = db.pool.acquire().await.unwrap();

    assert!(
        MemberService::is_member_in(&mut connection, workspace, member)
            .await
            .unwrap()
    );
    assert!(
        !MemberService::is_member_in(&mut connection, workspace, Uuid::now_v7())
            .await
            .unwrap()
    );
    assert!(
        !MemberService::is_member_in(&mut connection, Uuid::now_v7(), member)
            .await
            .unwrap()
    );
}
