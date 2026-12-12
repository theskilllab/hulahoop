//! A routine's firings as stored: one running at a time, finished once.

use super::*;
use crate::routines::routine::RoutineFiring;
use crate::services::RoutineFiringService;

fn firing(routine: &Routine, status: &str, started: &str) -> RoutineFiring {
    let started: DateTime<Utc> = started.parse().unwrap();
    RoutineFiring {
        id: Uuid::now_v7(),
        routine_id: routine.id,
        workspace_id: routine.workspace_id,
        trigger: "schedule".into(),
        status: status.into(),
        reason: (status != "running").then(|| "the previous firing was still running".into()),
        job_id: Some(Uuid::now_v7()),
        message_id: None,
        due_at: started,
        started_at: started,
        finished_at: (status != "running").then_some(started),
    }
}

async fn stored(db: &Db, workspace: Uuid) -> Routine {
    let one = routine(workspace, "Friday review", None);
    RoutineService::new(db).insert(&one).await.unwrap();
    one
}

/// The unique index holds one running firing; the second start is false.
#[tokio::test]
async fn start_returns_false_while_one_is_running() {
    let (db, workspace) = TestDb::new("routines").await;
    let one = stored(&db, workspace).await;
    let service = RoutineFiringService::new(&db);
    let first = firing(&one, "running", "2030-01-04T09:00:00Z");
    assert!(service.start(&first).await.unwrap());
    assert!(!service
        .start(&firing(&one, "running", "2030-01-04T09:01:00Z"))
        .await
        .unwrap());
    let running = service.running_of(one.id).await.unwrap().unwrap();
    assert_eq!((running.id, running.job_id), (first.id, first.job_id));
}

/// A finished row goes in beside a running one; the history is newest first.
#[tokio::test]
async fn recorded_firings_read_back_newest_first() {
    let (db, workspace) = TestDb::new("routines").await;
    let one = stored(&db, workspace).await;
    let service = RoutineFiringService::new(&db);
    let older = firing(&one, "running", "2030-01-04T09:00:00Z");
    let newer = firing(&one, "skipped", "2030-01-05T09:00:00Z");
    service.start(&older).await.unwrap();
    service.record(&newer).await.unwrap();
    let history = service.of_routine(one.id, 10).await.unwrap();
    let read: Vec<_> = history.iter().map(|f| (f.id, f.status.as_str())).collect();
    assert_eq!(read, [(newer.id, "skipped"), (older.id, "running")]);
    assert_eq!(
        service.get(newer.id).await.unwrap().reason.as_deref(),
        Some("the previous firing was still running")
    );
    assert!(service.get(Uuid::now_v7()).await.is_err());
}

/// `finish_in` ends a running firing once and leaves a finished one alone.
#[tokio::test]
async fn finish_in_does_nothing_to_a_row_that_is_not_running() {
    let (db, workspace) = TestDb::new("routines").await;
    let one = stored(&db, workspace).await;
    let service = RoutineFiringService::new(&db);
    let running = firing(&one, "running", "2030-01-04T09:00:00Z");
    let skipped = firing(&one, "skipped", "2030-01-04T09:01:00Z");
    service.start(&running).await.unwrap();
    service.record(&skipped).await.unwrap();

    let mut tx = db.pool.begin().await.unwrap();
    let finish = RoutineFiringService::finish_in;
    assert!(finish(&mut tx, running.id, "failed", Some("boom"), None)
        .await
        .unwrap());
    assert!(!finish(&mut tx, running.id, "sent", None, None)
        .await
        .unwrap());
    assert!(!finish(&mut tx, skipped.id, "sent", None, None)
        .await
        .unwrap());
    tx.commit().await.unwrap();

    let ended = service.get(running.id).await.unwrap();
    assert_eq!(
        (ended.status.as_str(), ended.reason.as_deref()),
        ("failed", Some("boom"))
    );
    assert!(ended.finished_at.is_some());
    assert_eq!(service.get(skipped.id).await.unwrap().status, "skipped");
    assert!(service.running_of(one.id).await.unwrap().is_none());
}

/// Stuck means running and started before the cut-off.
#[tokio::test]
async fn stuck_lists_running_firings_older_than_the_cut_off() {
    let (db, workspace) = TestDb::new("routines").await;
    let (one, two) = (
        stored(&db, workspace).await,
        routine(workspace, "Other", None),
    );
    RoutineService::new(&db).insert(&two).await.unwrap();
    let service = RoutineFiringService::new(&db);
    let old = firing(&one, "running", "2030-01-04T08:00:00Z");
    service.start(&old).await.unwrap();
    service
        .start(&firing(&two, "running", "2030-01-04T09:00:00Z"))
        .await
        .unwrap();
    service
        .record(&firing(&two, "failed", "2030-01-04T07:00:00Z"))
        .await
        .unwrap();
    let stuck = service
        .stuck("2030-01-04T08:30:00Z".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(stuck.iter().map(|f| f.id).collect::<Vec<_>>(), [old.id]);
}
