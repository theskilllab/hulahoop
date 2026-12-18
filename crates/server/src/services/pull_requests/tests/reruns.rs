//! The re-runs remembered for a pull request: one row per workflow run,
//! replaced when asked again, dropped for an older head, gone with the pull
//! request.

use super::{record, repository};
use crate::services::pull_requests::PullRequestService;
use chrono::{DateTime, Duration, Utc};

fn at(seconds: i64) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-18T12:00:00+00:00")
        .unwrap()
        .with_timezone(&Utc)
        + Duration::seconds(seconds)
}

#[tokio::test]
async fn asking_twice_for_one_run_keeps_one_row_with_the_newer_attempt_and_time() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    pulls
        .store(record(repo, 1, "open", false, "2026-12-01T10:00:00+00:00"))
        .await
        .unwrap();
    pulls
        .remember_rerun(repo, 1, "abc", (11, 1), at(0))
        .await
        .unwrap();
    pulls
        .remember_rerun(repo, 1, "abc", (11, 2), at(30))
        .await
        .unwrap();

    // Read through a second service on the same database, as after a restart.
    let rows = PullRequestService::new(&db)
        .reruns_of(repo, 1)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].run_id, rows[0].attempt), (11, 2));
    assert_eq!(rows[0].asked_at, at(30));
    assert_eq!(rows[0].head_sha, "abc");
}

#[tokio::test]
async fn another_head_is_forgotten_and_the_current_one_kept() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    pulls
        .store(record(repo, 1, "open", false, "2026-12-01T10:00:00+00:00"))
        .await
        .unwrap();
    pulls
        .remember_rerun(repo, 1, "old", (11, 1), at(0))
        .await
        .unwrap();
    pulls
        .remember_rerun(repo, 1, "abc", (12, 1), at(0))
        .await
        .unwrap();

    pulls
        .forget_reruns_of_other_heads(repo, 1, "abc")
        .await
        .unwrap();
    let left: Vec<i64> = pulls
        .reruns_of(repo, 1)
        .await
        .unwrap()
        .iter()
        .map(|row| row.run_id)
        .collect();
    assert_eq!(left, [12]);

    pulls.forget_reruns(repo, 1, &[12]).await.unwrap();
    assert!(pulls.reruns_of(repo, 1).await.unwrap().is_empty());
}

#[tokio::test]
async fn deleting_the_pull_request_deletes_its_reruns() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    pulls
        .store(record(repo, 1, "open", false, "2026-12-01T10:00:00+00:00"))
        .await
        .unwrap();
    pulls
        .remember_rerun(repo, 1, "abc", (11, 1), at(0))
        .await
        .unwrap();

    pulls.delete(repo, 1).await.unwrap();
    assert!(pulls.reruns_of(repo, 1).await.unwrap().is_empty());
}
