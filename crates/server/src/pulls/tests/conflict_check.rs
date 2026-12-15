//! After a base branch moves, the other open pull requests say "checking"
//! until GitHub answers, are asked again a bounded number of times, and hold
//! Approve and Merge meanwhile.

use super::*;
use crate::pulls::conflict_check::{ask_due, checking_reason, shown};
use chrono::Duration as Span;

const CHECKING: &str = "Checking for conflicts with main…";
const CONFLICT: &str = "This branch has conflicts with main; resolve them before merging";

/// Open pull requests `1..=count`, every one approved by someone else and
/// clean, synced once with a token.
async fn synced(count: i64) -> World {
    let world = world().await;
    world.fake.lock().unwrap().pulls = (1..=count)
        .map(|number| pull_json(number, "octo", &format!("sha{number}")))
        .collect();
    for number in 1..=count {
        world.approve(number);
    }
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    world
}

/// Merges `number` from Hulahoop, after GitHub starts answering `mergeable`
/// with `answer` for every other pull request. Returns when the check opened.
async fn merge_here(world: &World, number: i64, answer: Value) -> DateTime<Utc> {
    {
        let mut fake = world.fake.lock().unwrap();
        for pull in &mut fake.pulls {
            if pull["number"] != number {
                pull["mergeable"] = answer.clone();
            }
        }
    }
    world
        .engine
        .merge_pull_request(world.repo, number, MergeMethod::Squash, None)
        .await
        .unwrap();
    world.fake.lock().unwrap().pull_reads.clear();
    opened_at(world, if number == 1 { 2 } else { 1 }).await
}

async fn opened_at(world: &World, number: i64) -> DateTime<Utc> {
    PullRequestService::new(&world.engine.db)
        .find(world.repo, number)
        .await
        .unwrap()
        .unwrap()
        .conflict_check_since
        .expect("no conflict check was opened")
}

fn answer(world: &World, number: i64, mergeable: Value) {
    let mut fake = world.fake.lock().unwrap();
    let pull = fake
        .pulls
        .iter_mut()
        .find(|pull| pull["number"] == number)
        .unwrap();
    pull["mergeable"] = mergeable;
}

fn reads(world: &World, number: i64) -> usize {
    world
        .fake
        .lock()
        .unwrap()
        .pull_reads
        .get(&number)
        .copied()
        .unwrap_or(0)
}

async fn ask(world: &World, at: DateTime<Utc>) -> usize {
    world.engine.ask_waiting_conflict_checks(at).await.unwrap()
}

async fn detail(world: &World, number: i64) -> PullRequestDetail {
    world
        .engine
        .pull_request_detail(world.repo, number)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn a_merge_here_shows_the_others_as_checking_and_asks_for_a_sync_at_once() {
    let world = synced(3).await;
    world.engine.pull_sync.take();

    merge_here(&world, 3, json!(true)).await;

    // Before any sync: no old "clean" left on screen.
    let now = conflicts(&world).await;
    assert_eq!(now[&1], MergeableState::Checking);
    assert_eq!(now[&2], MergeableState::Checking);
    assert_eq!(
        world.engine.pull_sync.take(),
        Some(vec![world.repo]),
        "the merge did not ask for a sync of its repository"
    );

    let schema = gql::build_schema(world.engine.clone());
    let response = schema
        .execute("{ pullRequests(filter: OPEN) { number mergeable } }")
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    assert!(data["pullRequests"]
        .as_array()
        .unwrap()
        .iter()
        .all(|pull| pull["mergeable"] == "CHECKING"));

    // The requested sync: GitHub is still computing #2, and has #1.
    answer(&world, 1, json!(false));
    answer(&world, 2, Value::Null);
    world
        .engine
        .sync_pull_requests(Some(&[world.repo]))
        .await
        .unwrap();
    let after = conflicts(&world).await;
    assert_eq!(after[&1], MergeableState::Conflicting);
    assert_eq!(after[&2], MergeableState::Checking);
}

#[tokio::test]
async fn an_extra_ask_waits_its_delay_and_an_answer_ends_the_asking() {
    let world = synced(2).await;
    let since = merge_here(&world, 2, json!(true)).await;

    assert_eq!(ask(&world, since + Span::seconds(1)).await, 0);
    assert_eq!(reads(&world, 1), 0, "asked before the first delay");

    assert_eq!(ask(&world, since + Span::seconds(4)).await, 1);
    assert_eq!(reads(&world, 1), 1);
    assert_eq!(conflicts(&world).await[&1], MergeableState::Clean);

    for later in [10, 30, 60] {
        assert_eq!(ask(&world, since + Span::seconds(later)).await, 0);
    }
    assert_eq!(reads(&world, 1), 1, "asked again after GitHub answered");
}

#[tokio::test]
async fn a_pull_request_github_keeps_computing_is_asked_five_times_then_unconfirmed() {
    let world = synced(2).await;
    let since = merge_here(&world, 2, Value::Null).await;

    // Delays of 3, 5, 10, 20 and 30 s, each with a second to spare.
    for (asked, at) in [4, 10, 21, 42, 73].into_iter().enumerate() {
        assert_eq!(
            ask(&world, since + Span::seconds(at)).await,
            1,
            "ask at {at} s"
        );
        assert_eq!(reads(&world, 1), asked + 1);
        assert_eq!(
            conflicts(&world).await[&1],
            if asked < 4 {
                MergeableState::Checking
            } else {
                MergeableState::Unconfirmed
            }
        );
    }
    assert_eq!(ask(&world, since + Span::seconds(89)).await, 0);
    assert_eq!(reads(&world, 1), 5, "asked past the bound");
    assert_eq!(conflicts(&world).await[&1], MergeableState::Unconfirmed);

    // Not due yet: the second ask waits five seconds after the first.
    let world = synced(2).await;
    let since = merge_here(&world, 2, Value::Null).await;
    assert_eq!(ask(&world, since + Span::seconds(4)).await, 1);
    assert_eq!(ask(&world, since + Span::seconds(5)).await, 0);
    assert_eq!(reads(&world, 1), 1);
}

#[tokio::test]
async fn only_the_pull_request_still_waiting_is_asked_again() {
    let world = synced(3).await;
    let since = merge_here(&world, 3, Value::Null).await;
    answer(&world, 1, json!(true));

    assert_eq!(ask(&world, since + Span::seconds(4)).await, 2);
    assert_eq!(ask(&world, since + Span::seconds(10)).await, 1);
    assert_eq!(reads(&world, 1), 1);
    assert_eq!(reads(&world, 2), 2);
    let now = conflicts(&world).await;
    assert_eq!(now[&1], MergeableState::Clean);
    assert_eq!(now[&2], MergeableState::Checking);
}

#[tokio::test]
async fn a_rate_limit_stops_the_extra_asks_without_counting_them() {
    let world = synced(2).await;
    let since = merge_here(&world, 2, Value::Null).await;
    world
        .engine
        .github_cache
        .limit_until(Utc::now() + Span::hours(1));

    assert_eq!(ask(&world, since + Span::seconds(4)).await, 0);
    assert_eq!(reads(&world, 1), 0);
    let row = PullRequestService::new(&world.engine.db)
        .find(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.conflict_check_asks, 0);
    assert_eq!(conflicts(&world).await[&1], MergeableState::Checking);
}

#[tokio::test]
async fn while_checking_approve_and_merge_are_held_with_the_reason() {
    let world = synced(2).await;
    merge_here(&world, 2, Value::Null).await;

    let held = detail(&world, 1).await;
    assert_eq!(held.pull_request.mergeable, MergeableState::Checking);
    assert!(!held.can_merge);
    assert_eq!(held.merge_blocked_reason.as_deref(), Some(CHECKING));
    assert!(!held.can_approve);
    assert_eq!(held.approve_blocked_reason.as_deref(), Some(CHECKING));
    assert!(held.can_review, "a change request is not held");
    assert_eq!(held.review_blocked_reason, None);

    let refused = world
        .engine
        .merge_pull_request(world.repo, 1, MergeMethod::Squash, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(refused, CHECKING);
    let refused = world
        .engine
        .review_pull_request(world.repo, 1, ReviewEvent::Approve, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(refused, CHECKING);
    {
        let fake = world.fake.lock().unwrap();
        assert_eq!(fake.merges.len(), 1, "only #2's merge reached GitHub");
        assert!(fake.posted_reviews.is_empty());
    }

    world
        .engine
        .review_pull_request(world.repo, 1, ReviewEvent::RequestChanges, Some("Cap it"))
        .await
        .unwrap();
    assert_eq!(world.fake.lock().unwrap().posted_reviews.len(), 1);

    // GitHub answers: the buttons come back on their own.
    world.approve(1);
    answer(&world, 1, json!(true));
    let clean = detail(&world, 1).await;
    assert_eq!(clean.pull_request.mergeable, MergeableState::Clean);
    assert!(clean.can_merge, "{:?}", clean.merge_blocked_reason);
    assert!(clean.can_approve, "{:?}", clean.approve_blocked_reason);
}

#[tokio::test]
async fn a_conflict_found_after_checking_shows_the_existing_reason() {
    let world = synced(2).await;
    merge_here(&world, 2, Value::Null).await;
    answer(&world, 1, json!(false));

    let conflicting = detail(&world, 1).await;
    assert_eq!(
        conflicting.pull_request.mergeable,
        MergeableState::Conflicting
    );
    assert!(!conflicting.can_merge);
    assert_eq!(conflicting.merge_blocked_reason.as_deref(), Some(CONFLICT));
    assert!(
        conflicting.can_approve,
        "a conflict does not stop an approval"
    );
}

#[tokio::test]
async fn an_unconfirmed_check_gives_the_buttons_back() {
    let world = synced(2).await;
    merge_here(&world, 2, Value::Null).await;
    let pulls = PullRequestService::new(&world.engine.db);
    for _ in 0..5 {
        pulls
            .answer_conflict_check(world.repo, 1, None, Utc::now())
            .await
            .unwrap();
    }

    let unconfirmed = detail(&world, 1).await;
    assert_eq!(
        unconfirmed.pull_request.mergeable,
        MergeableState::Unconfirmed
    );
    assert!(
        unconfirmed.can_merge,
        "{:?}",
        unconfirmed.merge_blocked_reason
    );
    assert!(
        unconfirmed.can_approve,
        "{:?}",
        unconfirmed.approve_blocked_reason
    );

    world
        .engine
        .review_pull_request(world.repo, 1, ReviewEvent::Approve, None)
        .await
        .unwrap();
    world
        .engine
        .merge_pull_request(world.repo, 1, MergeMethod::Squash, None)
        .await
        .unwrap();
    assert_eq!(world.fake.lock().unwrap().merges.len(), 2);
}

#[tokio::test]
async fn the_detail_names_the_approve_gate_over_graphql() {
    let world = synced(2).await;
    merge_here(&world, 2, Value::Null).await;
    let schema = schema_as_owner(world.engine.clone()).await;
    let response = schema
        .execute(format!(
            "{{ pullRequest(repoId: \"{}\", number: 1) {{ canApprove approveBlockedReason canReview pullRequest {{ mergeable }} }} }}",
            world.repo
        ))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    assert_eq!(data["pullRequest"]["canApprove"], false);
    assert_eq!(data["pullRequest"]["approveBlockedReason"], CHECKING);
    assert_eq!(data["pullRequest"]["canReview"], true);
    assert_eq!(data["pullRequest"]["pullRequest"]["mergeable"], "CHECKING");
}

fn merged_on_github(number: i64) -> Value {
    let mut merged = pull_json(number, "octo", &format!("sha{number}"));
    merged["state"] = json!("closed");
    merged["merged"] = json!(true);
    merged["merged_at"] = json!(Utc::now().to_rfc3339());
    merged["closed_at"] = json!(Utc::now().to_rfc3339());
    merged
}

#[tokio::test]
async fn a_merge_the_sync_sees_puts_the_others_into_checking() {
    let world = synced(1).await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls.push(merged_on_github(2));
        fake.pulls[0]["mergeable"] = Value::Null;
    }
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(conflicts(&world).await[&1], MergeableState::Checking);
    opened_at(&world, 1).await;

    answer(&world, 1, json!(false));
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(conflicts(&world).await[&1], MergeableState::Conflicting);

    // GitHub has the answer in the same sync that sees the merge.
    let world = synced(1).await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls.push(merged_on_github(2));
        fake.pulls[0]["mergeable"] = json!(false);
    }
    world.engine.sync_pull_requests(None).await.unwrap();
    assert_eq!(conflicts(&world).await[&1], MergeableState::Conflicting);
    let row = PullRequestService::new(&world.engine.db)
        .find(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.conflict_check_since, None,
        "the answer closed the check"
    );
}

#[tokio::test]
async fn an_old_answer_carried_over_does_not_end_the_check() {
    let world = synced(2).await;
    let read_before = world.fake.lock().unwrap().pulls[0].clone();
    merge_here(&world, 2, Value::Null).await;

    let repo = world.engine.linked_repo(world.repo).await.unwrap().unwrap();
    let pulls = PullRequestService::new(&world.engine.db);
    for mergeable in [None, Some(MergeableState::Unknown)] {
        let before = pulls.find(world.repo, 1).await.unwrap();
        world
            .engine
            .store_pull(
                &repo,
                &read_before,
                ReviewState::Approved,
                AskedNow {
                    mergeable,
                    ..AskedNow::default()
                },
                before.as_ref(),
            )
            .await
            .unwrap();
        assert_eq!(
            conflicts(&world).await[&1],
            MergeableState::Checking,
            "{mergeable:?} ended the check"
        );
    }
}

fn t0() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-11T12:00:00+00:00")
        .unwrap()
        .with_timezone(&Utc)
}

fn secs(seconds: i64) -> DateTime<Utc> {
    t0() + Span::seconds(seconds)
}

#[test]
fn the_shown_answer_follows_the_open_check_and_the_bound() {
    for stored in [
        MergeableState::Clean,
        MergeableState::Conflicting,
        MergeableState::Unknown,
    ] {
        assert_eq!(shown(stored, None, 0, secs(1000)), stored);
        assert_eq!(
            shown(stored, Some(t0()), 0, secs(10)),
            MergeableState::Checking,
            "an open check hides {stored:?}"
        );
    }
    assert_eq!(
        shown(MergeableState::Unknown, Some(t0()), 4, secs(89)),
        MergeableState::Checking
    );
    assert_eq!(
        shown(MergeableState::Unknown, Some(t0()), 5, secs(10)),
        MergeableState::Unconfirmed,
        "five asks"
    );
    assert_eq!(
        shown(MergeableState::Unknown, Some(t0()), 0, secs(90)),
        MergeableState::Unconfirmed,
        "ninety seconds, asked or not"
    );
    assert_eq!(checking_reason("main"), CHECKING);
    assert_eq!(
        checking_reason("develop"),
        "Checking for conflicts with develop…"
    );
}

fn waiting_row(checked_at: Option<DateTime<Utc>>, asks: i64) -> CachedPull {
    CachedPull {
        repo_id: Uuid::now_v7(),
        number: 1,
        repo_name: "acme/widgets".into(),
        title: "Pull 1".into(),
        url: String::new(),
        state: "open".into(),
        draft: false,
        merged: false,
        author_login: "octo".into(),
        author_avatar_url: None,
        head_ref: "hul-1".into(),
        head_sha: "sha1".into(),
        base_ref: "main".into(),
        additions: 0,
        deletions: 0,
        changed_files: 0,
        review_state: "REVIEW_REQUESTED".into(),
        changes_requested: 0,
        requested_reviewers: "[]".into(),
        ci_state: "NONE".into(),
        ci_checked_at: None,
        mergeable: None,
        mergeable_checked_at: checked_at,
        conflict_check_since: Some(t0()),
        conflict_check_asks: asks,
        behind_by: None,
        created_at: t0(),
        updated_at: t0(),
        merged_at: None,
        issue_id: None,
    }
}

#[test]
fn an_extra_ask_is_due_its_delay_after_the_later_of_the_check_and_the_last_read() {
    assert_eq!(ask_due(&waiting_row(None, 0)), secs(3));
    assert_eq!(
        ask_due(&waiting_row(Some(secs(-600)), 0)),
        secs(3),
        "an answer read before the merge does not count"
    );
    assert_eq!(ask_due(&waiting_row(Some(secs(4)), 1)), secs(9));
    assert_eq!(ask_due(&waiting_row(Some(secs(10)), 2)), secs(20));
    assert_eq!(ask_due(&waiting_row(Some(secs(21)), 3)), secs(41));
    assert_eq!(ask_due(&waiting_row(Some(secs(42)), 4)), secs(72));
}
