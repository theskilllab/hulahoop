use super::*;
use crate::services::projects::NewProject;
use crate::services::repos::NewRepo;
use crate::services::testing::TestDb;
use crate::services::{ProjectService, RepoService};
use crate::tenancy::PROJECT_COLORS;

mod conflict_checks;

/// An empty database with one repository linked to GitHub.
pub(super) async fn repository() -> (TestDb, Uuid) {
    let (db, workspace_id) = TestDb::new("pulls").await;
    let project_id = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id: project_id,
            workspace_id,
            name: "Bali",
            prefix: "BAL",
            color: PROJECT_COLORS[0],
        },
    )
    .await
    .unwrap();
    let repo = RepoService::create_in(
        &mut tx,
        NewRepo {
            project_id,
            name: "app",
            remote_url: "https://github.com/example/thing",
            vcs: "jj",
            base_bookmark: "main",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (db, repo)
}

/// What a sync would store for pull request `number`.
pub(super) fn record(
    repo_id: Uuid,
    number: i64,
    state: &'static str,
    merged: bool,
    updated_at: &str,
) -> PullRecord<'static> {
    PullRecord {
        repo_id,
        number,
        repo_name: "example/thing",
        title: "A change",
        url: "https://github.com/example/thing/pull/1",
        state,
        draft: false,
        merged,
        author_login: "someone",
        author_avatar_url: None,
        head_ref: "feature",
        head_sha: "abc",
        base_ref: "main",
        additions: 1,
        deletions: 0,
        changed_files: 1,
        review_state: "none",
        changes_requested: 0,
        requested_reviewers: "[]",
        ci_state: "none",
        ci_checked_at: None,
        mergeable: None,
        mergeable_checked_at: None,
        conflicts_answered: false,
        behind_by: None,
        created_at: "2026-12-01T10:00:00+00:00".into(),
        updated_at: updated_at.into(),
        merged_at: None,
        closed_at: None,
    }
}

#[tokio::test]
async fn a_stored_pull_request_is_listed_counted_and_found() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    pulls
        .store(record(repo, 1, "open", false, "2026-12-01T10:00:00+00:00"))
        .await
        .unwrap();
    pulls
        .store(record(
            repo,
            2,
            "closed",
            false,
            "2026-12-01T11:00:00+00:00",
        ))
        .await
        .unwrap();

    assert_eq!(pulls.open_count().await.unwrap(), 1);
    let numbers: Vec<i64> = pulls
        .linked()
        .await
        .unwrap()
        .iter()
        .map(|p| p.number)
        .collect();
    assert_eq!(numbers, [2, 1], "most recently updated first");
    assert_eq!(pulls.of_repo(repo).await.unwrap().len(), 2);
    assert_eq!(
        pulls.find(repo, 1).await.unwrap().unwrap().title,
        "A change"
    );
    assert!(pulls.find(repo, 9).await.unwrap().is_none());

    pulls.delete(repo, 1).await.unwrap();
    assert!(pulls.find(repo, 1).await.unwrap().is_none());
}

#[tokio::test]
async fn an_older_read_does_not_undo_a_merge() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    pulls
        .store(record(repo, 1, "closed", true, "2026-12-01T12:00:00+00:00"))
        .await
        .unwrap();

    // A sync that read GitHub before the merge arrives afterwards.
    pulls
        .store(record(repo, 1, "open", false, "2026-12-01T11:00:00+00:00"))
        .await
        .unwrap();
    let kept = pulls.find(repo, 1).await.unwrap().unwrap();
    assert!(kept.merged);
    assert_eq!(kept.state, "closed");

    // Even one stamped the same second cannot reopen it.
    pulls
        .store(record(repo, 1, "open", false, "2026-12-01T12:00:00+00:00"))
        .await
        .unwrap();
    assert!(pulls.find(repo, 1).await.unwrap().unwrap().merged);
}

#[tokio::test]
async fn closed_pull_requests_are_pruned_by_age_and_open_ones_are_kept() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    pulls
        .store(record(
            repo,
            1,
            "closed",
            false,
            "2026-11-01T10:00:00+00:00",
        ))
        .await
        .unwrap();
    pulls
        .store(record(repo, 2, "open", false, "2026-11-01T10:00:00+00:00"))
        .await
        .unwrap();
    pulls
        .store(record(
            repo,
            3,
            "closed",
            false,
            "2026-12-01T10:00:00+00:00",
        ))
        .await
        .unwrap();

    pulls
        .prune_closed(repo, "2026-11-15T00:00:00+00:00")
        .await
        .unwrap();
    let mut left: Vec<i64> = pulls
        .of_repo(repo)
        .await
        .unwrap()
        .iter()
        .map(|p| p.number)
        .collect();
    left.sort_unstable();
    assert_eq!(left, [2, 3]);
}

#[tokio::test]
async fn a_repository_remembers_its_sync_and_how_it_last_merged() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    assert_eq!(pulls.last_merge_method(repo).await.unwrap(), None);
    assert!(pulls.sync_problems().await.unwrap().is_empty());

    pulls
        .set_sync_problem(repo, "GitHub is rate limiting")
        .await
        .unwrap();
    assert_eq!(
        pulls.sync_problems().await.unwrap(),
        [(repo, "GitHub is rate limiting".to_string())]
    );
    pulls.record_sync(repo, None).await.unwrap();
    assert!(
        pulls.sync_problems().await.unwrap().is_empty(),
        "a clean sync clears it"
    );

    pulls.set_last_merge_method(repo, "squash").await.unwrap();
    assert_eq!(
        pulls.last_merge_method(repo).await.unwrap().as_deref(),
        Some("squash")
    );
}

#[tokio::test]
async fn waiting_comments_are_kept_named_and_dropped_together() {
    let (db, repo) = repository().await;
    let pulls = PullRequestService::new(&db);
    let comment = |body: &str| PendingComment {
        id: Uuid::now_v7(),
        path: "src/lib.rs".into(),
        line: 3,
        side: "RIGHT".into(),
        body: body.into(),
        created_at: Utc::now(),
    };
    let (first, second, third) = (comment("one"), comment("two"), comment("three"));
    for waiting in [&first, &second, &third] {
        pulls.add_comment(repo, 7, waiting, "you").await.unwrap();
    }
    pulls.name_comments("octocat").await.unwrap();

    let bodies: Vec<String> = pulls
        .pending_comments(repo, 7)
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.body)
        .collect();
    assert_eq!(bodies, ["one", "two", "three"]);
    assert!(pulls.pending_comments(repo, 8).await.unwrap().is_empty());

    assert!(pulls.delete_comment(first.id).await.unwrap());
    assert!(!pulls.delete_comment(first.id).await.unwrap());
    pulls.delete_comments(&[second.id, third.id]).await.unwrap();
    assert!(pulls.pending_comments(repo, 7).await.unwrap().is_empty());
}
