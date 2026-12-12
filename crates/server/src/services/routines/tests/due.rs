//! Which routines are due, and claiming one due time once.

use super::*;

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

/// Due means active, not deleted and its time come, soonest first.
#[tokio::test]
async fn due_leaves_out_stopped_deleted_and_later_routines() {
    let (db, workspace) = TestDb::new("routines").await;
    let service = RoutineService::new(&db);
    let mut later = routine(workspace, "Later", None);
    later.next_fire_at = Some(at("2030-01-04T09:00:01Z"));
    let mut soonest = routine(workspace, "Soonest", None);
    soonest.next_fire_at = Some(at("2030-01-03T09:00:00Z"));
    let on_time = routine(workspace, "On time", None);
    let mut stopped = routine(workspace, "Stopped", None);
    stopped.active = false;
    let mut deleted = routine(workspace, "Deleted", None);
    deleted.deleted_at = Some(Utc::now());
    for one in [&later, &on_time, &stopped, &deleted, &soonest] {
        service.insert(one).await.unwrap();
    }
    assert_eq!(
        ids(service.due(at("2030-01-04T09:00:00Z")).await.unwrap()),
        [soonest.id, on_time.id]
    );
}

/// Two ticks on one due time: the first moves it, the second finds it moved.
#[tokio::test]
async fn claim_due_wins_once_and_loses_the_second_time() {
    let (db, workspace) = TestDb::new("routines").await;
    let service = RoutineService::new(&db);
    let one = routine(workspace, "Friday review", None);
    service.insert(&one).await.unwrap();
    let (old, new) = (one.next_fire_at.unwrap(), at("2030-01-11T09:00:00Z"));
    assert!(service.claim_due(one.id, old, new).await.unwrap());
    assert!(!service.claim_due(one.id, old, new).await.unwrap());
    assert_eq!(
        stored_next(&db, one.id).await.as_deref(),
        Some("2030-01-11T09:00:00Z")
    );
}

/// A stopped routine is not claimed, even at its stored time.
#[tokio::test]
async fn claim_due_refuses_a_stopped_routine() {
    let (db, workspace) = TestDb::new("routines").await;
    let service = RoutineService::new(&db);
    let mut stopped = routine(workspace, "Friday review", None);
    stopped.active = false;
    service.insert(&stopped).await.unwrap();
    let old = stopped.next_fire_at.unwrap();
    let new = at("2030-01-11T09:00:00Z");
    assert!(!service.claim_due(stopped.id, old, new).await.unwrap());
}
