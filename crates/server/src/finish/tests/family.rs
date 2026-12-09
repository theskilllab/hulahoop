//! Done-when 4: a sub-task moved to Done this way settles, lets the next
//! sub-task start and, as the last, finishes its parent; and a parent that
//! has not finished is not moved to Done by hand, since its sub-tasks decide.

use super::*;
use crate::services::IssueLinkService;

#[tokio::test]
async fn sub_tasks_moved_to_done_release_the_next_and_finish_the_parent() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(31));
    put_pull(&world, merged_pull(32));
    let parent = repo_less_task(&world, "in_progress").await;
    let first = task(&world, "in_review", Some(31)).await;
    let second = task(&world, "todo", Some(32)).await;
    let links = IssueLinkService::new(&world.engine.db);
    let now = Utc::now().to_rfc3339();
    links.place_under(first, parent, &now).await.unwrap();
    links.place_under(second, parent, &now).await.unwrap();
    links.add_after(second, first, &now).await.unwrap();
    let first_key = get(&world, first).await.issue_key;
    let second_task = get(&world, second).await;
    assert!(world.engine.held_by(&second_task).await.unwrap().is_some());

    move_to_done(&world, first, None).await.unwrap();
    assert_eq!(get(&world, first).await.merged_at, Some(merged_time()));
    let second_task = get(&world, second).await;
    assert_eq!(world.engine.held_by(&second_task).await.unwrap(), None);
    // Shown as settled: nothing before the second sub-task is unsettled.
    assert!(
        !links
            .unsettled_keys(second, true)
            .await
            .unwrap()
            .contains(&first_key),
        "{first_key} still shows unsettled"
    );

    sqlx::query("update issues set status = 'in_review' where id = ?")
        .bind(second)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    move_to_done(&world, second, None).await.unwrap();
    assert_eq!(get(&world, second).await.merged_at, Some(merged_time()));
    let parent = get(&world, parent).await;
    assert_eq!(parent.status, "done");
    assert!(parent.merged_at.is_some());
}

#[tokio::test]
async fn a_parent_moved_to_done_by_hand_is_refused_without_asking_github() {
    let world = signed_in().await;
    let parent = task(&world, "in_review", None).await;
    let open = task(&world, "in_progress", Some(33)).await;
    IssueLinkService::new(&world.engine.db)
        .place_under(open, parent, &Utc::now().to_rfc3339())
        .await
        .unwrap();

    let refused = move_to_done(&world, parent, None).await.unwrap_err();
    assert!(
        refused.to_string().contains("its status follows from them"),
        "{refused}"
    );
    let parent = get(&world, parent).await;
    assert_eq!(parent.status, "in_review");
    assert_eq!(parent.merged_at, None);
    assert!(
        world.fake.lock().unwrap().pull_reads.is_empty(),
        "a parent has no pull request to read"
    );
}
