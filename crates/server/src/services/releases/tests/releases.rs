//! What each release holds, what is not released, and a preview at a commit
//! (plan D2, D4–D8).

use super::*;

#[tokio::test]
async fn a_release_lists_the_tasks_merged_since_the_previous_tag() {
    let mut fixture = Fixture::new().await;
    fixture.record(10, &[("v0.1.2", 3), ("v0.1.3", 6)]).await;
    let first = fixture.done(Some(commit(2))).await;
    let between = fixture.done(Some(commit(4))).await;
    let on_tag = fixture.done(Some(commit(6))).await;
    let after = fixture.done(Some(commit(8))).await;

    let releases = fixture.read().await;

    assert!(releases.known);
    assert_eq!(tag_names(&releases), ["v0.1.3", "v0.1.2"], "newest first");
    let latest = release(&releases, "v0.1.3");
    assert_eq!(keys(&latest.tasks), [between.clone(), on_tag.clone()]);
    assert_eq!(latest.previous_tag.as_deref(), Some("v0.1.2"));
    assert_eq!(latest.revision, commit(6));
    assert!(!latest.prerelease);
    let earlier = release(&releases, "v0.1.2");
    assert_eq!(keys(&earlier.tasks), [first]);
    assert_eq!(earlier.previous_tag, None);
    assert_eq!(keys(&releases.unreleased), [after]);
    assert!(releases.unreleased[0].on_base);
    assert_eq!(releases.unreleased[0].merge_revision, commit(8));
    assert_eq!(releases.suggested_version.as_deref(), Some("v0.1.4"));
}

#[tokio::test]
async fn a_preview_at_a_commit_after_the_last_tag_stops_at_that_commit() {
    let mut fixture = Fixture::new().await;
    fixture.record(10, &[("v0.1.2", 3), ("v0.1.3", 6)]).await;
    fixture.done(Some(commit(5))).await;
    let up_to = fixture.done(Some(commit(8))).await;
    let at = fixture.done(Some(commit(9))).await;
    let later = fixture.done(Some(commit(10))).await;
    let service = ReleaseService::new(&fixture.db);

    let preview = service
        .preview(fixture.repo, Some(&commit(9)), false)
        .await
        .unwrap();
    assert_eq!(preview.revision, commit(9));
    assert_eq!(preview.previous_tag.as_deref(), Some("v0.1.3"));
    assert_eq!(keys(&preview.tasks), [up_to.clone(), at.clone()]);
    assert_eq!(preview.suggested_version.as_deref(), Some("v0.1.4"));

    let short = service
        .preview(fixture.repo, Some(&commit(9)[..7]), false)
        .await
        .unwrap();
    assert_eq!(short.revision, commit(9), "a 7-character prefix resolves");
    assert_eq!(keys(&short.tasks), [up_to.clone(), at.clone()]);

    let head = service.preview(fixture.repo, None, false).await.unwrap();
    assert_eq!(head.revision, commit(10), "no commit means the newest");
    assert_eq!(keys(&head.tasks), [up_to, at, later]);
}

#[tokio::test]
async fn a_commit_not_on_the_line_is_refused_naming_the_base_and_the_last_fetch() {
    let fixture = Fixture::new().await;
    fixture.record(4, &[("v0.1.0", 2)]).await;

    let refused = ReleaseService::new(&fixture.db)
        .preview(fixture.repo, Some("deadbeefdeadbeef"), false)
        .await
        .unwrap_err()
        .to_string();

    assert!(refused.contains("main"), "{refused}");
    assert!(refused.contains("as of the last fetch"), "{refused}");
}

#[tokio::test]
async fn a_full_release_after_pre_releases_lists_their_tasks_too() {
    let mut fixture = Fixture::new().await;
    fixture
        .record(
            8,
            &[
                ("v0.1.0", 1),
                ("v0.2.0-rc1", 3),
                ("v0.2.0-rc2", 5),
                ("v0.2.0", 7),
            ],
        )
        .await;
    let in_rc1 = fixture.done(Some(commit(2))).await;
    let in_rc2 = fixture.done(Some(commit(4))).await;
    let in_final = fixture.done(Some(commit(6))).await;

    let releases = fixture.read().await;

    let full = release(&releases, "v0.2.0");
    assert!(!full.prerelease);
    assert_eq!(full.previous_tag.as_deref(), Some("v0.1.0"));
    assert_eq!(
        keys(&full.tasks),
        [in_rc1.clone(), in_rc2.clone(), in_final]
    );
    let rc1 = release(&releases, "v0.2.0-rc1");
    assert!(rc1.prerelease);
    assert_eq!(keys(&rc1.tasks), [in_rc1]);
    let rc2 = release(&releases, "v0.2.0-rc2");
    assert!(rc2.prerelease);
    assert_eq!(rc2.previous_tag.as_deref(), Some("v0.2.0-rc1"));
    assert_eq!(keys(&rc2.tasks), [in_rc2], "only what came after rc1");
    assert_eq!(releases.suggested_version.as_deref(), Some("v0.2.1"));
}

#[tokio::test]
async fn a_pre_release_preview_counts_from_the_last_release_of_either_kind() {
    let mut fixture = Fixture::new().await;
    fixture.record(6, &[("v0.1.0", 1), ("v0.2.0-rc1", 3)]).await;
    let before_rc = fixture.done(Some(commit(2))).await;
    let after_rc = fixture.done(Some(commit(5))).await;
    let service = ReleaseService::new(&fixture.db);

    let full = service.preview(fixture.repo, None, false).await.unwrap();
    assert_eq!(full.previous_tag.as_deref(), Some("v0.1.0"));
    assert_eq!(keys(&full.tasks), [before_rc, after_rc.clone()]);

    let pre = service.preview(fixture.repo, None, true).await.unwrap();
    assert_eq!(pre.previous_tag.as_deref(), Some("v0.2.0-rc1"));
    assert_eq!(keys(&pre.tasks), [after_rc]);
}

#[tokio::test]
async fn a_repository_with_no_tags_has_everything_unreleased_and_no_version() {
    let mut fixture = Fixture::new().await;
    fixture.record(5, &[]).await;
    let first = fixture.done(Some(commit(2))).await;
    let second = fixture.done(Some(commit(4))).await;

    let releases = fixture.read().await;

    assert!(releases.known);
    assert!(releases.releases.is_empty());
    assert_eq!(keys(&releases.unreleased), [first.clone(), second.clone()]);
    assert_eq!(releases.suggested_version, None);
    let preview = ReleaseService::new(&fixture.db)
        .preview(fixture.repo, None, false)
        .await
        .unwrap();
    assert_eq!(preview.previous_tag, None);
    assert_eq!(keys(&preview.tasks), [first, second]);
    assert_eq!(preview.suggested_version, None);
}

#[tokio::test]
async fn a_repository_no_fetch_has_recorded_is_not_known() {
    let mut fixture = Fixture::new().await;
    fixture.done(Some(commit(2))).await;

    let releases = fixture.read().await;

    assert!(!releases.known);
    assert!(releases.releases.is_empty());
    assert_eq!(releases.suggested_version, None);
}

#[tokio::test]
async fn a_task_with_no_merge_recorded_is_in_no_release_and_no_error() {
    let mut fixture = Fixture::new().await;
    fixture.record(6, &[("v0.1.0", 3)]).await;
    let merged = fixture.done(Some(commit(2))).await;
    let unmerged = fixture.done(None).await;
    let later = fixture.done(Some(commit(5))).await;

    let releases = fixture.read().await;

    assert_eq!(keys(&release(&releases, "v0.1.0").tasks), [merged]);
    assert_eq!(keys(&releases.unreleased), [later.as_str()]);
    let preview = ReleaseService::new(&fixture.db)
        .preview(fixture.repo, None, false)
        .await
        .unwrap();
    assert_eq!(keys(&preview.tasks), [later]);
    assert!(!keys(&preview.tasks).contains(&unmerged));
}

#[tokio::test]
async fn a_merge_off_the_base_line_is_unreleased_off_base_and_never_previewed() {
    let mut fixture = Fixture::new().await;
    fixture.record(6, &[("v0.1.0", 3)]).await;
    let off_line = fixture.done(Some("f".repeat(40))).await;
    let on_line = fixture.done(Some(commit(5))).await;

    let releases = fixture.read().await;

    assert!(release(&releases, "v0.1.0").tasks.is_empty());
    assert_eq!(
        keys(&releases.unreleased),
        [on_line.clone(), off_line],
        "off the line last"
    );
    assert!(releases.unreleased[0].on_base);
    assert!(!releases.unreleased[1].on_base);
    let preview = ReleaseService::new(&fixture.db)
        .preview(fixture.repo, None, false)
        .await
        .unwrap();
    assert_eq!(keys(&preview.tasks), [on_line]);
}

#[tokio::test]
async fn only_finished_tasks_are_listed() {
    let mut fixture = Fixture::new().await;
    fixture.record(4, &[("v0.1.0", 3)]).await;
    let done = fixture.done(Some(commit(2))).await;
    fixture.task("in_review", Some(commit(2)), None).await;

    let releases = fixture.read().await;

    assert_eq!(keys(&release(&releases, "v0.1.0").tasks), [done]);
}

#[tokio::test]
async fn tasks_of_another_milestone_and_of_none_are_listed_alike() {
    let mut fixture = Fixture::new().await;
    fixture.record(6, &[("v0.1.0", 4)]).await;
    let beta = fixture.milestone("Beta").await;
    let launch = fixture.milestone("Launch").await;
    let in_beta = fixture.task("done", Some(commit(1)), Some(beta)).await;
    let in_launch = fixture.task("done", Some(commit(2)), Some(launch)).await;
    let in_none = fixture.task("done", Some(commit(3)), None).await;
    let later_in_launch = fixture.task("done", Some(commit(5)), Some(launch)).await;
    let later_in_none = fixture.task("done", Some(commit(6)), None).await;

    let releases = fixture.read().await;

    assert_eq!(
        keys(&release(&releases, "v0.1.0").tasks),
        [in_beta, in_launch, in_none]
    );
    assert_eq!(keys(&releases.unreleased), [later_in_launch, later_in_none]);
}

#[tokio::test]
async fn only_pre_releases_suggest_no_version() {
    let mut fixture = Fixture::new().await;
    fixture.record(4, &[("v0.1.0-rc1", 2)]).await;
    let task = fixture.done(Some(commit(1))).await;

    let releases = fixture.read().await;

    assert_eq!(keys(&release(&releases, "v0.1.0-rc1").tasks), [task]);
    assert_eq!(releases.suggested_version, None);
}

#[tokio::test]
async fn a_tag_off_the_line_or_not_a_version_is_not_a_release() {
    let mut fixture = Fixture::new().await;
    let commits: Vec<String> = (1..=5).map(commit).collect();
    let tags = [
        tag("v0.1.0", 2),
        tag("latest", 4),
        RecordedTag {
            name: "v0.1.1".into(),
            revision: "e".repeat(40),
            tagged_at: None,
        },
    ];
    ReleaseHistoryService::new(&fixture.db)
        .record(fixture.repo, 1, &commits, &tags)
        .await
        .unwrap();
    let after = fixture.done(Some(commit(3))).await;

    let releases = fixture.read().await;

    assert_eq!(tag_names(&releases), ["v0.1.0"]);
    assert_eq!(keys(&releases.unreleased), [after]);
    assert_eq!(releases.suggested_version.as_deref(), Some("v0.1.1"));
}
