//! Done-when 6 and 7: a task already Done with a merged pull request and no
//! `merged_at` is repaired at start, once; a task GitHub answered for is never
//! asked about again, and one GitHub could not be asked about is asked again.

use super::*;

/// A task left Done with pull request `pr` and no merge recorded, last
/// touched a while ago.
async fn left_done(world: &World, pr: i64) -> (Uuid, String) {
    let issue = task(world, "done", Some(pr)).await;
    let touched = "2026-02-01T00:00:00+00:00";
    sqlx::query("update issues set updated_at = ? where id = ?")
        .bind(touched)
        .bind(issue)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    (issue, touched.to_string())
}

async fn checked_at(world: &World, issue: Uuid) -> Option<String> {
    sqlx::query_scalar("select merge_checked_at from issues where id = ?")
        .bind(issue)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap()
}

async fn updated_at(world: &World, issue: Uuid) -> String {
    sqlx::query_scalar("select updated_at from issues where id = ?")
        .bind(issue)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_done_task_with_a_merged_pull_request_gets_its_merge_once() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(41));
    let (issue, touched) = left_done(&world, 41).await;

    world.engine.repair_missed_merges().await.unwrap();
    let task = get(&world, issue).await;
    assert_eq!(task.status, "done");
    assert_eq!(task.merged_at, Some(merged_time()));
    assert_eq!(task.merge_revision.as_deref(), Some(MERGE_SHA));
    assert_eq!(
        base_of(&world).await.as_deref(),
        Some(OLD_BASE),
        "the base has moved on since; the repair leaves it"
    );
    assert!(comments(&world, issue).await.is_empty());
    assert_eq!(
        updated_at(&world, issue).await,
        touched,
        "old tasks stay put in lists"
    );
    assert_eq!(reads_of(&world, 41), 1);

    world.engine.repair_missed_merges().await.unwrap();
    assert_eq!(reads_of(&world, 41), 1, "the repair ran a second time");
}

#[tokio::test]
async fn a_done_task_whose_pull_request_did_not_merge_is_asked_about_once() {
    let world = signed_in().await;
    put_pull(&world, open_pull(42));
    let (issue, _) = left_done(&world, 42).await;

    world.engine.repair_missed_merges().await.unwrap();
    let task = get(&world, issue).await;
    assert_eq!(task.merged_at, None);
    assert_eq!(task.merge_revision, None);
    assert!(checked_at(&world, issue).await.is_some());

    world.engine.repair_missed_merges().await.unwrap();
    assert_eq!(reads_of(&world, 42), 1);
}

#[tokio::test]
async fn a_pull_request_github_cannot_show_is_left_and_asked_again_next_start() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(43));
    world.fake.lock().unwrap().broken.push(43);
    let (issue, _) = left_done(&world, 43).await;

    world.engine.repair_missed_merges().await.unwrap();
    let task = get(&world, issue).await;
    assert_eq!(task.merged_at, None);
    assert_eq!(checked_at(&world, issue).await, None);

    world.fake.lock().unwrap().broken.clear();
    world.engine.repair_missed_merges().await.unwrap();
    assert_eq!(reads_of(&world, 43), 2);
    assert_eq!(get(&world, issue).await.merged_at, Some(merged_time()));
}

#[tokio::test]
async fn the_repair_leaves_tasks_that_are_not_its_business() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(44));
    let open = task(&world, "in_review", Some(44)).await;
    let recorded = task(&world, "in_review", Some(44)).await;
    world.engine.merge_issue(recorded).await.unwrap();
    let reads_before = reads_of(&world, 44);

    world.engine.repair_missed_merges().await.unwrap();
    assert_eq!(reads_of(&world, 44), reads_before);
    assert_eq!(get(&world, open).await.merged_at, None);
}
