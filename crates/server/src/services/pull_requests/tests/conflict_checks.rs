//! The conflict check a merge leaves waiting on GitHub's answer: opened on the
//! other open pull requests, answered, counted and closed in the row itself.

use super::{record, repository};
use crate::services::pull_requests::{CachedPull, PullRequestService};
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

const LIMIT: i64 = 5;

/// Three open pull requests and a closed one, each with a known answer.
async fn stored(pulls: &PullRequestService<'_>, repo: Uuid) {
    for (number, state) in [(1, "open"), (2, "open"), (3, "open"), (4, "closed")] {
        let mut row = record(repo, number, state, false, "2026-12-01T10:00:00+00:00");
        row.mergeable = Some("clean".into());
        row.mergeable_checked_at = Some("2026-12-01T10:00:00+00:00".into());
        row.conflicts_answered = true;
        pulls.store(row).await.unwrap();
    }
}

async fn row(pulls: &PullRequestService<'_>, repo: Uuid, number: i64) -> CachedPull {
    pulls.find(repo, number).await.unwrap().unwrap()
}

fn at(seconds: i64) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-11T12:00:00+00:00")
        .unwrap()
        .with_timezone(&Utc)
        + Duration::seconds(seconds)
}

fn waiting(rows: &[CachedPull]) -> Vec<i64> {
    let mut numbers: Vec<i64> = rows.iter().map(|row| row.number).collect();
    numbers.sort_unstable();
    numbers
}

#[tokio::test]
async fn a_merge_opens_a_check_on_the_other_open_pull_requests_and_drops_their_answers() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    stored(&pulls, repo).await;

    pulls.open_conflict_checks(repo, 3, at(0)).await.unwrap();

    for number in [1, 2] {
        let open = row(&pulls, repo, number).await;
        assert_eq!(open.mergeable, None, "#{number} kept its old answer");
        assert_eq!(open.mergeable_checked_at, None);
        assert_eq!(open.conflict_check_since, Some(at(0)));
        assert_eq!(open.conflict_check_asks, 0);
    }
    let merged = row(&pulls, repo, 3).await;
    assert_eq!(
        merged.conflict_check_since, None,
        "the merged one is left alone"
    );
    assert_eq!(merged.mergeable.as_deref(), Some("clean"));
    let closed = row(&pulls, repo, 4).await;
    assert_eq!(
        closed.conflict_check_since, None,
        "a closed one has no base to conflict with"
    );

    assert_eq!(
        waiting(&pulls.waiting_conflict_checks(LIMIT).await.unwrap()),
        [1, 2]
    );
}

#[tokio::test]
async fn one_check_is_opened_on_one_open_pull_request() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    stored(&pulls, repo).await;

    pulls.open_conflict_check(repo, 2, at(0)).await.unwrap();
    pulls.open_conflict_check(repo, 4, at(0)).await.unwrap();

    let opened = row(&pulls, repo, 2).await;
    assert_eq!(opened.conflict_check_since, Some(at(0)));
    assert_eq!(opened.mergeable, None);
    assert_eq!(row(&pulls, repo, 1).await.conflict_check_since, None);
    assert_eq!(
        row(&pulls, repo, 4).await.conflict_check_since,
        None,
        "a closed pull request gets no check"
    );
    assert_eq!(
        waiting(&pulls.waiting_conflict_checks(LIMIT).await.unwrap()),
        [2]
    );
}

#[tokio::test]
async fn an_answer_closes_the_check_and_a_null_counts_an_ask() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    stored(&pulls, repo).await;
    pulls.open_conflict_checks(repo, 3, at(0)).await.unwrap();

    pulls
        .answer_conflict_check(repo, 1, None, at(4))
        .await
        .unwrap();
    let still = row(&pulls, repo, 1).await;
    assert_eq!(
        still.conflict_check_since,
        Some(at(0)),
        "a null keeps it open"
    );
    assert_eq!(still.conflict_check_asks, 1);
    assert_eq!(still.mergeable, None);
    assert_eq!(still.mergeable_checked_at, Some(at(4)));

    pulls
        .answer_conflict_check(repo, 1, Some("conflicting"), at(10))
        .await
        .unwrap();
    let answered = row(&pulls, repo, 1).await;
    assert_eq!(answered.mergeable.as_deref(), Some("conflicting"));
    assert_eq!(answered.mergeable_checked_at, Some(at(10)));
    assert_eq!(answered.conflict_check_since, None);
    assert_eq!(answered.conflict_check_asks, 0);

    assert_eq!(
        waiting(&pulls.waiting_conflict_checks(LIMIT).await.unwrap()),
        [2]
    );

    // A row with no open check is not touched by a late answer.
    let before = row(&pulls, repo, 1).await;
    pulls
        .answer_conflict_check(repo, 1, None, at(12))
        .await
        .unwrap();
    let after = row(&pulls, repo, 1).await;
    assert_eq!(after.mergeable, before.mergeable);
    assert_eq!(after.mergeable_checked_at, before.mergeable_checked_at);
    assert_eq!(after.conflict_check_asks, 0);
    assert_eq!(after.conflict_check_since, None);
}

#[tokio::test]
async fn a_check_asked_up_to_the_limit_is_no_longer_waiting() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    stored(&pulls, repo).await;
    pulls.open_conflict_check(repo, 1, at(0)).await.unwrap();

    for ask in 1..=LIMIT {
        assert_eq!(
            waiting(&pulls.waiting_conflict_checks(LIMIT).await.unwrap()),
            [1]
        );
        pulls
            .answer_conflict_check(repo, 1, None, at(ask * 10))
            .await
            .unwrap();
    }
    assert!(pulls
        .waiting_conflict_checks(LIMIT)
        .await
        .unwrap()
        .is_empty());
    let given_up = row(&pulls, repo, 1).await;
    assert_eq!(given_up.conflict_check_asks, LIMIT);
    assert_eq!(
        given_up.conflict_check_since,
        Some(at(0)),
        "the check stays open, so the row can say it was not confirmed"
    );
}

#[tokio::test]
async fn closing_a_check_forgets_it() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    stored(&pulls, repo).await;
    pulls.open_conflict_check(repo, 1, at(0)).await.unwrap();
    pulls
        .answer_conflict_check(repo, 1, None, at(4))
        .await
        .unwrap();

    pulls.close_conflict_check(repo, 1).await.unwrap();
    let closed = row(&pulls, repo, 1).await;
    assert_eq!(closed.conflict_check_since, None);
    assert_eq!(closed.conflict_check_asks, 0);
    assert!(pulls
        .waiting_conflict_checks(LIMIT)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_stored_row_keeps_an_open_check_unless_it_carries_an_answer() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    stored(&pulls, repo).await;
    pulls.open_conflict_check(repo, 1, at(0)).await.unwrap();
    pulls
        .answer_conflict_check(repo, 1, None, at(4))
        .await
        .unwrap();

    // A sync that carries the old answer over, read before the merge.
    let mut carried = record(repo, 1, "open", false, "2026-12-01T10:00:00+00:00");
    carried.mergeable = Some("clean".into());
    carried.mergeable_checked_at = Some("2026-12-01T10:00:00+00:00".into());
    carried.conflicts_answered = false;
    pulls.store(carried).await.unwrap();
    let kept = row(&pulls, repo, 1).await;
    assert_eq!(kept.conflict_check_since, Some(at(0)));
    assert_eq!(kept.conflict_check_asks, 1);

    // GitHub's own answer closes it.
    let mut answered = record(repo, 1, "open", false, "2026-12-01T10:00:00+00:00");
    answered.mergeable = Some("conflicting".into());
    answered.mergeable_checked_at = Some(at(20).to_rfc3339());
    answered.conflicts_answered = true;
    pulls.store(answered).await.unwrap();
    let closed = row(&pulls, repo, 1).await;
    assert_eq!(closed.conflict_check_since, None);
    assert_eq!(closed.conflict_check_asks, 0);
    assert_eq!(closed.mergeable.as_deref(), Some("conflicting"));

    // A pull request that is no longer open has no check to wait on.
    pulls.open_conflict_check(repo, 2, at(0)).await.unwrap();
    let mut merged = record(repo, 2, "closed", true, "2026-12-01T11:00:00+00:00");
    merged.conflicts_answered = false;
    pulls.store(merged).await.unwrap();
    assert_eq!(row(&pulls, repo, 2).await.conflict_check_since, None);

    // A new row starts with no check.
    pulls
        .store(record(repo, 9, "open", false, "2026-12-01T10:00:00+00:00"))
        .await
        .unwrap();
    let new = row(&pulls, repo, 9).await;
    assert_eq!(new.conflict_check_since, None);
    assert_eq!(new.conflict_check_asks, 0);
}
