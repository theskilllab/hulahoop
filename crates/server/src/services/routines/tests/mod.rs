use super::*;
use crate::services::testing::TestDb;
use chrono::Duration;
use std::collections::HashSet;
use std::{env, fs};

/// A routine as the engine would hand the service one.
fn routine(workspace: Uuid, name: &str, job: Option<Uuid>) -> Routine {
    let now = Utc::now();
    Routine {
        id: Uuid::now_v7(),
        workspace_id: workspace,
        created_by: None,
        created_job_id: job,
        name: name.into(),
        prompt: "Sum up what moved on the board.".into(),
        every: "weekly".into(),
        at: "09:00".into(),
        weekday: Some(5),
        active: true,
        next_fire_at: Some("2030-01-04T09:00:00Z".parse().unwrap()),
        deleted_at: None,
        created_at: now,
        updated_at: now,
    }
}

async fn stored_next(db: &Db, id: Uuid) -> Option<String> {
    sqlx::query_scalar("select next_fire_at from routines where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

fn ids(list: Vec<Routine>) -> Vec<Uuid> {
    list.into_iter().map(|routine| routine.id).collect()
}

/// The migration adds the `routines` table and the workspace's time zone.
#[tokio::test]
async fn the_migration_adds_the_table_and_the_time_zone() {
    let (db, _) = TestDb::new("routines").await;
    let columns = |table: &str| {
        sqlx::query_scalar::<_, String>("select name from pragma_table_info(?) order by cid")
            .bind(table.to_string())
            .fetch_all(&db.pool)
    };
    assert_eq!(
        columns("routines").await.unwrap().join(" "),
        "id workspace_id created_by created_job_id name prompt every at weekday active \
         next_fire_at deleted_at created_at updated_at"
    );
    assert!(columns("workspaces")
        .await
        .unwrap()
        .iter()
        .any(|name| name == "time_zone"));
}

/// Two migrations with one number break every fresh database, and nothing
/// at compile time says so.
#[test]
fn no_two_migrations_share_a_number() {
    let mut seen = HashSet::new();
    for entry in fs::read_dir(env::current_dir().unwrap().join("migrations")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let number = name.split('_').next().unwrap().to_string();
        assert!(
            seen.insert(number),
            "{name} shares its number with another migration"
        );
    }
}

/// What is inserted reads back by id; `get` refuses an unknown id.
#[tokio::test]
async fn a_routine_reads_back_as_it_was_stored() {
    let (db, workspace) = TestDb::new("routines").await;
    let service = RoutineService::new(&db);
    let new = routine(workspace, "Friday review", None);
    service.insert(&new).await.unwrap();

    let read = service.get(new.id).await.unwrap();
    assert_eq!(
        (read.name.as_str(), read.weekday, read.active),
        ("Friday review", Some(5), true)
    );
    assert_eq!(read.next_fire_at, new.next_fire_at);
    assert_eq!(
        stored_next(&db, new.id).await.as_deref(),
        Some("2030-01-04T09:00:00Z")
    );
    assert!(service.find(Uuid::now_v7()).await.unwrap().is_none());
    assert!(service.get(Uuid::now_v7()).await.is_err());
}

/// `save` writes what can change. A deleted routine leaves the list, the
/// count, the active ones and `named`, while `find` still has it; a stopped
/// one is listed but not active.
#[tokio::test]
async fn a_saved_deletion_hides_a_routine_from_every_list() {
    let (db, workspace) = TestDb::new("routines").await;
    let service = RoutineService::new(&db);
    let first = routine(workspace, "Friday review", None);
    let mut stopped = routine(workspace, "Monday plan", None);
    stopped.active = false;
    stopped.next_fire_at = None;
    let live = routine(workspace, "Daily notes", None);
    for one in [&first, &stopped, &live] {
        service.insert(one).await.unwrap();
    }
    assert_eq!(service.count(workspace).await.unwrap(), 3);
    assert_eq!(
        service
            .named(workspace, "FRIDAY review")
            .await
            .unwrap()
            .map(|r| r.id),
        Some(first.id)
    );

    let mut gone = first.clone();
    (gone.active, gone.next_fire_at, gone.deleted_at) = (false, None, Some(Utc::now()));
    gone.prompt = "Changed.".into();
    service.save(&gone).await.unwrap();

    assert_eq!(
        ids(service.list(workspace).await.unwrap()),
        [stopped.id, live.id]
    );
    assert_eq!(ids(service.active_in(workspace).await.unwrap()), [live.id]);
    assert_eq!(service.count(workspace).await.unwrap(), 2);
    assert!(service
        .named(workspace, "Friday review")
        .await
        .unwrap()
        .is_none());
    let kept = service.find(first.id).await.unwrap().unwrap();
    assert!(kept.deleted() && kept.prompt == "Changed.");
    assert_eq!(stored_next(&db, first.id).await, None);
}

/// The routines a job made, deleted ones included, oldest first.
#[tokio::test]
async fn created_by_job_includes_deleted_ones_oldest_first() {
    let (db, workspace) = TestDb::new("routines").await;
    let service = RoutineService::new(&db);
    let job = Uuid::now_v7();
    let older = routine(workspace, "Friday review", Some(job));
    let mut newer = routine(workspace, "Monday plan", Some(job));
    newer.created_at = older.created_at + Duration::seconds(1);
    let other = routine(workspace, "Other", Some(Uuid::now_v7()));
    for one in [&newer, &older, &other] {
        service.insert(one).await.unwrap();
    }
    let mut gone = older.clone();
    gone.deleted_at = Some(Utc::now());
    service.save(&gone).await.unwrap();

    assert_eq!(
        ids(service.created_by_job(job).await.unwrap()),
        [older.id, newer.id]
    );
}

/// `set_next` stamps whole seconds, UTC, with `Z`, and `None` clears it.
#[tokio::test]
async fn set_next_stamps_whole_seconds_with_z() {
    let (db, workspace) = TestDb::new("routines").await;
    let service = RoutineService::new(&db);
    let new = routine(workspace, "Friday review", None);
    service.insert(&new).await.unwrap();

    let when: DateTime<Utc> = "2031-06-06T02:00:00.750Z".parse().unwrap();
    service.set_next(new.id, Some(when)).await.unwrap();
    assert_eq!(
        stored_next(&db, new.id).await.as_deref(),
        Some("2031-06-06T02:00:00Z")
    );
    service.set_next(new.id, None).await.unwrap();
    assert_eq!(stored_next(&db, new.id).await, None);
}

mod due;
mod firings;
