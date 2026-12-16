//! A sub-task ranks by its parent's priority, date and place in the line,
//! through real rows and a real claim.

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

/// A family's next sub-task stands at the place its piece took, ahead of
/// a piece that entered later, though that piece's run is older.
#[tokio::test]
async fn a_pieces_next_sub_task_goes_before_a_piece_entered_later() {
    let world = world("family-place").await;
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
    let next_run = queued_ago(&world, next, 5).await;
    queued_ago(&world, other, 30).await;

    assert_eq!(claimed_with(&world, one_slot()).await, Some(next_run.id));
}

/// A sub-task ranks by its parent's milestone date, not its own: with an
/// undated parent it goes after a dated piece, whatever its own date.
#[tokio::test]
async fn a_sub_task_is_ranked_by_its_parents_date() {
    let world = world("family-date").await;
    let parent = task(&world, 1, true).await;
    let sub_task = task(&world, 2, true).await;
    let dated = task(&world, 3, true).await;
    IssueLinkService::new(&world.engine.db)
        .place_under(sub_task, parent, AT)
        .await
        .unwrap();
    standing(&world, parent, "in_progress", "medium", None).await;
    standing(&world, sub_task, "todo", "medium", Some("2026-01-01")).await;
    standing(&world, dated, "todo", "medium", Some("2026-09-01")).await;
    queued_ago(&world, sub_task, 9).await;
    let dated_run = queued_ago(&world, dated, 5).await;

    assert_eq!(claimed_with(&world, one_slot()).await, Some(dated_run.id));
}
