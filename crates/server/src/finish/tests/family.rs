//! Done-when 4: a sub-task moved to Done this way settles, lets the next
//! sub-task start and, as the last, finishes its parent; and a parent that
//! has not finished is not moved to Done by hand or by Merge, since its
//! sub-tasks decide.

use super::*;
use crate::services::{AgentService, IssueLinkService, RepoService};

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

#[tokio::test]
async fn merge_on_a_parent_that_has_not_finished_is_refused_and_releases_nothing() {
    let world = signed_in().await;
    let parent = task(&world, "in_review", None).await;
    let open = task(&world, "in_progress", Some(34)).await;
    let waiting = task(&world, "todo", None).await;
    let links = IssueLinkService::new(&world.engine.db);
    let now = Utc::now().to_rfc3339();
    links.place_under(open, parent, &now).await.unwrap();
    links.add_after(waiting, parent, &now).await.unwrap();
    let jobs_before = jobs(&world).await.len();

    let refused = world.engine.merge_issue(parent).await.unwrap_err();
    assert!(
        refused.to_string().contains("its status follows from them"),
        "{refused}"
    );
    assert_nothing_written(&world, parent, "in_review", jobs_before).await;
    let moves_to_done: i64 = sqlx::query_scalar(
        "select count(*) from issue_events where issue_id = ? and to_status = 'done'",
    )
    .bind(parent)
    .fetch_one(&world.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(moves_to_done, 0, "the parent never passed through Done");
    let waiting = get(&world, waiting).await;
    assert!(world.engine.held_by(&waiting).await.unwrap().is_some());
    assert!(world.fake.lock().unwrap().pull_reads.is_empty());
}

#[tokio::test]
async fn a_sub_task_closed_this_way_releases_what_waited() {
    let world = signed_in().await;
    implementer(&world).await;
    let parent = repo_less_task(&world, "in_progress").await;
    let first = task(&world, "in_review", None).await;
    let second = task(&world, "todo", None).await;
    let third = task(&world, "todo", None).await;
    let links = IssueLinkService::new(&world.engine.db);
    let now = Utc::now().to_rfc3339();
    links.place_under(first, parent, &now).await.unwrap();
    links.place_under(second, parent, &now).await.unwrap();
    links.add_after(second, first, &now).await.unwrap();
    links.add_after(third, first, &now).await.unwrap();
    let first_key = get(&world, first).await.issue_key;
    for waiting in [second, third] {
        let waiting = get(&world, waiting).await;
        assert!(world.engine.held_by(&waiting).await.unwrap().is_some());
    }

    move_to_done(&world, first, None).await.unwrap();
    let closed = get(&world, first).await;
    assert_eq!(closed.status, "done");
    assert!(closed.merged_at.is_some());
    for waiting in [second, third] {
        let waiting = get(&world, waiting).await;
        assert_eq!(world.engine.held_by(&waiting).await.unwrap(), None);
    }
    assert!(
        !links
            .unsettled_keys(second, true)
            .await
            .unwrap()
            .contains(&first_key),
        "{first_key} still shows unsettled"
    );
    let queued: i64 =
        sqlx::query_scalar("select count(*) from runs where issue_id = ? and status = 'queued'")
            .bind(third)
            .fetch_one(&world.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(queued, 1, "the task after the closed one started");
}

/// The agent the default document names for To do, past its preflight on
/// an onboarded repository, so a released task there is dispatched.
async fn implementer(world: &World) {
    RepoService::new(&world.engine.db)
        .mark_onboarded(world.repo)
        .await
        .unwrap();
    let (agent, now) = (Uuid::now_v7(), Utc::now());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Implementer','pi','model-x',?,?)")
        .bind(agent).bind(world.workspace).bind(now).bind(now)
        .execute(&world.engine.db.pool).await.unwrap();
    AgentService::new(&world.engine.db)
        .record_preflight(agent, world.repo, true, "probed")
        .await
        .unwrap();
}
