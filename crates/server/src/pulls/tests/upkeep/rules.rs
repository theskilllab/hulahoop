//! The parts of the two actions that need no button: when each is offered,
//! which words of GitHub's reach the person, how long an update waits for the
//! head, and the pull request as the person tools and `Issue.pullRequest`
//! read it.

use super::*;
use crate::pulls::tests::world as fresh_world;
use crate::pulls::upkeep::{github_said, offered};
use anyhow::anyhow;

/// Done when 3, as a table: `(open, merged, ci, behind_by)` and whether
/// re-run and update are offered.
#[test]
fn each_action_is_offered_only_on_an_open_pull_request_that_needs_it() {
    use CiState::{Failing, None as NoCi, Passing, Running};
    let table = [
        ((true, false, Failing, Some(0)), (true, false)),
        ((true, false, Failing, Some(3)), (true, true)),
        ((true, false, Failing, None), (true, false)),
        ((true, false, Passing, Some(3)), (false, true)),
        ((true, false, Running, Some(3)), (false, true)),
        ((true, false, NoCi, Some(1)), (false, true)),
        ((true, false, Passing, Some(0)), (false, false)),
        ((true, false, Running, None), (false, false)),
        ((false, false, Failing, Some(3)), (false, false)),
        ((false, true, Failing, Some(3)), (false, false)),
        ((false, true, Passing, None), (false, false)),
        ((true, true, Failing, Some(3)), (false, false)),
    ];
    for ((open, merged, ci, behind), expected) in table {
        assert_eq!(
            offered(open, merged, ci, behind),
            expected,
            "open {open}, merged {merged}, {ci:?}, behind {behind:?}"
        );
    }
}

/// Decision 1: GitHub's own reason, after `send`'s "): "; an error without a
/// status is given whole.
#[test]
fn github_said_keeps_only_githubs_reason() {
    let refused = anyhow!(GithubError {
        status: Some(422),
        message: "GitHub refused PUT /repos/acme/widgets/pulls/1/update-branch (422 Unprocessable Entity): merge conflict between base and head".into(),
        rate_limited_until: None,
    });
    assert_eq!(
        github_said(&refused),
        "merge conflict between base and head"
    );

    let wrapped = refused.context("updating #1");
    assert_eq!(
        github_said(&wrapped),
        "merge conflict between base and head"
    );

    let unreachable = anyhow!(GithubError {
        status: None,
        message: "GitHub could not be reached (PUT /repos/acme/widgets/pulls/1/update-branch): connection refused".into(),
        rate_limited_until: None,
    });
    assert_eq!(
        github_said(&unreachable),
        "GitHub could not be reached (PUT /repos/acme/widgets/pulls/1/update-branch): connection refused"
    );

    let other = anyhow!("disk full").context("storing #1");
    assert_eq!(github_said(&other), "storing #1: disk full");
}

/// Decision 5: GitHub accepts the update and the head never moves within the
/// reads; the row comes back as it was.
#[tokio::test]
async fn a_head_that_never_moves_returns_the_row_unchanged() {
    let (world, issue) = linked("success").await;
    world.fake.lock().unwrap().upkeep.head_stays = true;
    let pull = world
        .engine
        .update_branch_waiting(world.repo, 1, Duration::from_millis(1))
        .await
        .unwrap();
    assert_eq!(pull.head_sha, HEAD);
    assert_eq!(pull.behind_by, Some(3));
    assert_eq!(world.fake.lock().unwrap().upkeep.updates.len(), 1);
    let cached = row(&world, issue).await;
    assert_eq!(cached["headSha"], HEAD);
    assert_eq!(cached["behindBy"], 3);
}

/// Decision 5: each round reads first, so a head that has already moved
/// costs no wait however long the wait is.
#[tokio::test]
async fn a_head_that_moved_at_once_costs_no_wait() {
    let (world, _) = linked("success").await;
    let waiting = world
        .engine
        .update_branch_waiting(world.repo, 1, Duration::from_secs(60));
    let pull = time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("waited although the head had moved")
        .unwrap();
    assert_eq!(pull.head_sha, updated(HEAD));
    assert_eq!(pull.behind_by, Some(0));
}

/// Decision 6: CI on the moved head reads as running when the head had CI,
/// and the conflict check is the fresh one.
#[tokio::test]
async fn an_updated_head_with_ci_reads_as_running() {
    let (world, _) = linked("success").await;
    let pull = world
        .engine
        .update_branch_waiting(world.repo, 1, Duration::from_millis(1))
        .await
        .unwrap();
    assert_eq!(pull.ci_state, CiState::Running);
    assert_eq!(pull.mergeable, MergeableState::Clean);
    assert!(!pull.can_update_branch);
}

/// Decision 7: the cached row of a task, and the shape the person tools
/// answer with.
#[tokio::test]
async fn a_tasks_pull_request_is_its_cached_row() {
    let (world, issue) = linked("failure").await;
    let task = IssueService::new(&world.engine.db)
        .get(issue)
        .await
        .unwrap();
    let pull = world
        .engine
        .task_pull_request(&task)
        .await
        .unwrap()
        .expect("WID-1 has #1");
    assert_eq!(pull.number, 1);
    assert_eq!(pull.behind_by, Some(3));
    assert!(pull.can_rerun_checks);
    assert!(pull.can_update_branch);
    assert_eq!(pull.upkeep_blocked_reason, None);
    assert_eq!(
        pull.upkeep_json(),
        json!({
            "number": 1,
            "url": "https://github.com/acme/widgets/pull/1",
            "head": HEAD,
            "ci": "failing",
            "behind_by": 3,
        })
    );

    let bare = fresh_world().await;
    let lone = bare.task("in_progress", 0).await;
    sqlx::query("update issues set pr_number = null where id = ?")
        .bind(lone)
        .execute(&bare.engine.db.pool)
        .await
        .unwrap();
    let lone = IssueService::new(&bare.engine.db).get(lone).await.unwrap();
    assert!(bare
        .engine
        .task_pull_request(&lone)
        .await
        .unwrap()
        .is_none());
}
