use super::*;
use crate::services::testing::TestDb;
use crate::services::MemberService;
use hulahoop_entity::prelude::{Users, WorkspaceMembers};
use sea_orm::TransactionTrait;

/// An empty database, which starts with its one local workspace.
async fn server() -> (TestDb, Uuid) {
    let (db, local) = TestDb::new("workspaces").await;
    (db, local)
}

#[tokio::test]
async fn the_oldest_workspace_is_the_one_people_join() {
    let (db, local) = server().await;
    let workspaces = WorkspaceService::new(&db);
    let bali = workspaces.create("Bali", "BAL").await.unwrap();

    assert_eq!(workspaces.primary().await.unwrap(), local);
    let ids: Vec<Uuid> = workspaces
        .list()
        .await
        .unwrap()
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(ids, [local, bali.id]);
    assert_eq!(bali.default_prefix, "BAL");
    assert!(workspaces.get(Uuid::now_v7()).await.is_err());
}

#[tokio::test]
async fn two_workspaces_with_one_name_get_slugs_of_their_own() {
    let (db, _) = server().await;
    let workspaces = WorkspaceService::new(&db);
    let first = workspaces.create("Team Bali!", "BAL").await.unwrap();
    let second = workspaces.create("Team Bali!", "BA2").await.unwrap();
    assert_eq!(first.slug, "team-bali");
    assert_eq!(second.slug, "team-bali-2");
    assert_eq!(workspaces.free_slug("???").await.unwrap(), "workspace");
}

#[tokio::test]
async fn a_rename_and_lumis_model_are_stored() {
    let (db, local) = server().await;
    let workspaces = WorkspaceService::new(&db);
    workspaces.rename(local, "Home", "HOM").await.unwrap();
    let after = workspaces
        .set_lumi(local, "pi", "provider/model")
        .await
        .unwrap();
    assert_eq!(after.name, "Home");
    assert_eq!(after.default_prefix, "HOM");
    assert_eq!(after.lumi_harness.as_deref(), Some("pi"));
    assert_eq!(after.lumi_model.as_deref(), Some("provider/model"));
}

#[tokio::test]
async fn ids_can_be_read_inside_a_transaction() {
    let (db, local) = server().await;
    let tx = db.orm.begin().await.unwrap();
    assert_eq!(WorkspaceService::ids_in(&tx).await.unwrap(), [local]);
}

#[tokio::test]
async fn lumis_harnesses_are_listed_once_and_only_when_chosen() {
    let (db, local) = server().await;
    let workspaces = WorkspaceService::new(&db);
    let before = workspaces.lumi_harnesses_in_use().await.unwrap().unwrap();
    assert!(!before.contains(&"claude_code".to_string()));

    let other = workspaces.create("Bali", "BAL").await.unwrap();
    workspaces
        .set_lumi(local, "claude_code", "m")
        .await
        .unwrap();
    workspaces
        .set_lumi(other.id, "claude_code", "m")
        .await
        .unwrap();
    let after = workspaces.lumi_harnesses_in_use().await.unwrap().unwrap();
    assert_eq!(after, ["claude_code"]);
}

/// A person with no workspace yet, by SQL: the users table is all it needs.
async fn person(db: &TestDb, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into users (id, name, email, created_at) values (?, ?, ?, ?)")
        .bind(id)
        .bind(name)
        .bind(format!("{name}@example.test"))
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn a_person_gets_only_the_workspaces_they_are_a_member_of() {
    let (db, _local) = server().await;
    let workspaces = WorkspaceService::new(&db);
    let bali = workspaces.create("Bali", "BAL").await.unwrap();
    let joined = person(&db, "Tamsin").await;
    MemberService::new(&db)
        .add_owner(bali.id, joined)
        .await
        .unwrap();
    let ids: Vec<Uuid> = workspaces
        .of_member(joined)
        .await
        .unwrap()
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(ids, [bali.id]);
}

#[tokio::test]
async fn a_person_in_no_workspace_gets_an_empty_list() {
    let (db, _local) = server().await;
    let nobody = person(&db, "Orrin").await;
    let found = WorkspaceService::new(&db).of_member(nobody).await.unwrap();
    assert!(found.is_empty());
}

#[tokio::test]
async fn the_first_start_writes_one_user_one_workspace_and_its_owner() {
    let db = TestDb::bare("workspaces-seed").await;
    let id = WorkspaceService::new(&db).seed_local().await.unwrap();

    let users = Users::find().all(&db.orm).await.unwrap();
    let workspaces = Workspaces::find().all(&db.orm).await.unwrap();
    let members = WorkspaceMembers::find().all(&db.orm).await.unwrap();
    assert_eq!(users.len(), 1, "one user");
    assert_eq!(workspaces.len(), 1, "one workspace");
    assert_eq!(members.len(), 1, "one membership");
    let (user, workspace, member) = (&users[0], &workspaces[0], &members[0]);
    assert_eq!(
        (
            user.name.as_str(),
            user.email.as_deref(),
            user.password_hash.as_deref()
        ),
        ("you", None, None)
    );
    assert_eq!(workspace.id, id);
    assert_eq!(
        (
            workspace.name.as_str(),
            workspace.slug.as_str(),
            workspace.default_prefix.as_str()
        ),
        ("Local", "local", "LOC")
    );
    assert_eq!(
        (
            workspace.lumi_harness.as_deref(),
            workspace.lumi_model.as_deref()
        ),
        (None, None)
    );
    assert_eq!(
        workspace.created_at, user.created_at,
        "both written at one moment"
    );
    assert_eq!(
        (member.workspace_id, member.user_id, member.role.as_str()),
        (id, user.id, "owner")
    );
}

#[tokio::test]
async fn a_second_start_keeps_the_workspace_it_found() {
    let db = TestDb::bare("workspaces-seed-again").await;
    let workspaces = WorkspaceService::new(&db);
    let first = workspaces.seed_local().await.unwrap();
    let again = workspaces.seed_local().await.unwrap();

    assert_eq!(again, first);
    assert_eq!(Users::find().all(&db.orm).await.unwrap().len(), 1);
    assert_eq!(Workspaces::find().all(&db.orm).await.unwrap().len(), 1);
    assert_eq!(
        WorkspaceMembers::find().all(&db.orm).await.unwrap().len(),
        1
    );
}
