//! Recording the base line and tags a fetch reports (plan "Contract" and
//! `ReleaseHistoryService::record`).

use super::*;
use std::ops::RangeInclusive;

fn line(positions: RangeInclusive<i64>) -> Vec<String> {
    positions.map(commit).collect()
}

#[tokio::test]
async fn a_fetch_appends_to_the_line_after_the_stored_head() {
    let fixture = Fixture::new().await;
    let history = ReleaseHistoryService::new(&fixture.db);
    assert_eq!(history.head(fixture.repo).await.unwrap(), None);

    history
        .record(fixture.repo, 1, &line(1..=3), &[])
        .await
        .unwrap();
    assert_eq!(
        history.head(fixture.repo).await.unwrap(),
        Some((commit(3), 3))
    );
    history
        .record(fixture.repo, 4, &line(4..=5), &[])
        .await
        .unwrap();
    assert_eq!(
        history.head(fixture.repo).await.unwrap(),
        Some((commit(5), 5))
    );
    history.record(fixture.repo, 6, &[], &[]).await.unwrap();
    assert_eq!(
        history.head(fixture.repo).await.unwrap(),
        Some((commit(5), 5))
    );
}

#[tokio::test]
async fn a_fetch_from_position_one_replaces_the_whole_line() {
    let mut fixture = Fixture::new().await;
    let history = ReleaseHistoryService::new(&fixture.db);
    history
        .record(fixture.repo, 1, &line(1..=5), &[])
        .await
        .unwrap();
    let rewritten = vec!["b".repeat(40), "c".repeat(40)];
    history
        .record(fixture.repo, 1, &rewritten, &[])
        .await
        .unwrap();

    assert_eq!(
        history.head(fixture.repo).await.unwrap(),
        Some(("c".repeat(40), 2))
    );
    let old = fixture.done(Some(commit(4))).await;
    let releases = fixture.read().await;
    assert_eq!(keys(&releases.unreleased), [old]);
    assert!(
        !releases.unreleased[0].on_base,
        "the old commit left the line"
    );
}

#[tokio::test]
async fn a_stale_append_that_does_not_follow_the_head_is_skipped() {
    let fixture = Fixture::new().await;
    let history = ReleaseHistoryService::new(&fixture.db);
    history
        .record(fixture.repo, 1, &line(1..=5), &[])
        .await
        .unwrap();

    history
        .record(fixture.repo, 8, &line(8..=9), &[])
        .await
        .unwrap();

    assert_eq!(
        history.head(fixture.repo).await.unwrap(),
        Some((commit(5), 5))
    );
}

#[tokio::test]
async fn tags_are_replaced_whole_on_every_fetch() {
    let fixture = Fixture::new().await;
    let history = ReleaseHistoryService::new(&fixture.db);
    history
        .record(
            fixture.repo,
            1,
            &line(1..=4),
            &[tag("v1.0.0", 2), tag("v1.1.0", 3)],
        )
        .await
        .unwrap();

    history
        .record(fixture.repo, 5, &line(5..=5), &[tag("v1.1.0", 4)])
        .await
        .unwrap();

    let releases = fixture.read().await;
    assert_eq!(tag_names(&releases), ["v1.1.0"], "a deleted tag goes");
    assert_eq!(
        release(&releases, "v1.1.0").revision,
        commit(4),
        "a moved tag moves"
    );
}

#[tokio::test]
async fn clearing_forgets_the_line_and_the_tags() {
    let fixture = Fixture::new().await;
    let history = ReleaseHistoryService::new(&fixture.db);
    history
        .record(fixture.repo, 1, &line(1..=3), &[tag("v1.0.0", 2)])
        .await
        .unwrap();

    history.clear(fixture.repo).await.unwrap();

    assert_eq!(history.head(fixture.repo).await.unwrap(), None);
    let releases = fixture.read().await;
    assert!(!releases.known);
    assert!(releases.releases.is_empty());
}
