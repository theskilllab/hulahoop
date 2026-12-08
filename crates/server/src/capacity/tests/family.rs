//! A sub-task ranks by its parent's priority, and an underway family's next
//! sub-task goes before older work of the same priority, through real rows
//! and a real claim.

use super::*;
use crate::services::IssueLinkService;

const AT: &str = "2026-12-01T12:00:00+00:00";

async fn priority_of(world: &World, issue: Uuid) -> String {
    sqlx::query_scalar("select priority from issues where id = ?")
        .bind(issue)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap()
}

async fn set_priority(world: &World, issue: Uuid, priority: &str) {
    sqlx::query("update issues set priority = ? where id = ?")
        .bind(priority)
        .bind(issue)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

/// Done when 1: the sub-task's own `high` does not count; the parent's
/// `low` does, until the parent is raised. The sub-task's row is untouched.
#[tokio::test]
async fn a_sub_task_is_ranked_by_its_parents_priority() {
    let world = world("family-priority").await;
    let parent = task(&world, 1, true).await;
    let sub_task = task(&world, 2, true).await;
    let medium = task(&world, 3, true).await;
    let newer_medium = task(&world, 4, true).await;
    IssueLinkService::new(&world.engine.db)
        .place_under(sub_task, parent, AT)
        .await
        .unwrap();
    standing(&world, parent, "in_progress", "low", None).await;
    standing(&world, sub_task, "todo", "high", None).await;
    standing(&world, medium, "todo", "medium", None).await;
    standing(&world, newer_medium, "todo", "medium", None).await;
    let sub_run = queued_ago(&world, sub_task, 9).await;
    let medium_run = queued_ago(&world, medium, 5).await;
    queued_ago(&world, newer_medium, 4).await;

    assert_eq!(
        claimed_with(&world, one_slot()).await,
        Some(medium_run.id),
        "the parent is low, so a medium task goes first"
    );
    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(medium_run.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();

    set_priority(&world, parent, "high").await;
    assert_eq!(
        claimed_with(&world, one_slot()).await,
        Some(sub_run.id),
        "raising the parent moves the sub-task's queued run"
    );
    assert_eq!(priority_of(&world, sub_task).await, "high");
}

/// Done when 2, with rows: once a sibling is Done, the family's next To do
/// sub-task goes before an older unrelated To do task of the same priority.
#[tokio::test]
async fn an_underway_familys_next_sub_task_is_claimed_before_an_older_task() {
    let world = world("family-underway").await;
    let parent = task(&world, 1, true).await;
    let first = task(&world, 2, true).await;
    let next = task(&world, 3, true).await;
    let other = task(&world, 4, true).await;
    let links = IssueLinkService::new(&world.engine.db);
    for child in [first, next] {
        links.place_under(child, parent, AT).await.unwrap();
    }
    standing(&world, parent, "in_progress", "medium", None).await;
    standing(&world, first, "done", "medium", None).await;
    standing(&world, next, "todo", "medium", None).await;
    standing(&world, other, "todo", "medium", None).await;
    queued_ago(&world, other, 30).await;
    let next_run = queued_ago(&world, next, 5).await;

    assert_eq!(claimed_with(&world, one_slot()).await, Some(next_run.id));
}

/// Done when 4, with rows: the first sub-task of a family where nothing has
/// started (its own queued run does not count) waits behind an older task.
#[tokio::test]
async fn a_family_that_has_not_started_gets_no_head_start() {
    let world = world("family-not-started").await;
    let parent = task(&world, 1, true).await;
    let first = task(&world, 2, true).await;
    let other = task(&world, 3, true).await;
    IssueLinkService::new(&world.engine.db)
        .place_under(first, parent, AT)
        .await
        .unwrap();
    standing(&world, parent, "todo", "medium", None).await;
    standing(&world, first, "todo", "medium", None).await;
    standing(&world, other, "todo", "medium", None).await;
    let other_run = queued_ago(&world, other, 30).await;
    queued_ago(&world, first, 5).await;

    assert_eq!(claimed_with(&world, one_slot()).await, Some(other_run.id));
}
