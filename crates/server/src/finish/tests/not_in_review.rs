//! Done-when 5, the rule the plan gives (D3) for a task that is not In
//! review: a task whose pull request GitHub says is merged reaches Done in
//! one move with the merge recorded, unless a run is queued or running; any
//! other move the document does not declare is refused as before. The board
//! offers Done where the server will accept it.

use super::*;
use crate::auth::CurrentUser;
use crate::gql;
use async_graphql::Request;

#[tokio::test]
async fn a_blocked_task_whose_pull_request_merged_moves_to_done_with_the_merge() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(11));
    let issue = task(&world, "blocked", Some(11)).await;

    let moved = move_to_done(&world, issue, Some(owner(&world).await))
        .await
        .unwrap();
    assert_eq!(moved.status, "done");
    assert_eq!(moved.status_before_blocked, None);
    assert_merge_recorded(&world, issue).await;
}

#[tokio::test]
async fn an_in_progress_task_whose_pull_request_merged_moves_to_done_too() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(12));
    let issue = task(&world, "in_progress", Some(12)).await;

    move_to_done(&world, issue, None).await.unwrap();
    assert_merge_recorded(&world, issue).await;
}

#[tokio::test]
async fn a_blocked_task_whose_pull_request_is_open_stays_blocked() {
    let world = signed_in().await;
    put_pull(&world, open_pull(13));
    let issue = task(&world, "blocked", Some(13)).await;
    let jobs_before = jobs(&world).await.len();

    let refused = move_to_done(&world, issue, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        "The document does not move `Blocked` to Done, and pull request #13 is still open on GitHub."
    );
    assert_nothing_written(&world, issue, "blocked", jobs_before).await;
}

#[tokio::test]
async fn a_blocked_task_with_a_live_run_is_refused() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(14));
    let issue = task(&world, "blocked", Some(14)).await;
    world.run(issue, "queued").await;
    let key = get(&world, issue).await.issue_key;
    let jobs_before = jobs(&world).await.len();

    let refused = move_to_done(&world, issue, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        format!("{key} has a run in progress. Cancel it or let it finish, then move the task.")
    );
    assert_nothing_written(&world, issue, "blocked", jobs_before).await;
}

#[tokio::test]
async fn a_blocked_task_without_a_pull_request_is_refused_without_asking_github() {
    let world = signed_in().await;
    let issue = task(&world, "blocked", None).await;

    let refused = move_to_done(&world, issue, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.starts_with("the document does not move `Blocked` to Done. It names"),
        "{refused}"
    );
    assert!(world.fake.lock().unwrap().pull_reads.is_empty());
    assert_eq!(get(&world, issue).await.status, "blocked");
}

#[tokio::test]
async fn the_merge_button_closes_a_blocked_task_whose_pull_request_merged() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(15));
    let issue = task(&world, "blocked", Some(15)).await;

    world.engine.merge_issue(issue).await.unwrap();
    assert_merge_recorded(&world, issue).await;
}

async fn gql_as_owner(world: &World, query: String) -> Result<Value, String> {
    let request = Request::new(query).data(CurrentUser {
        id: owner(world).await,
    });
    let response = gql::build_schema(world.engine.clone())
        .execute(request)
        .await;
    match response.errors.first() {
        Some(error) => Err(error.message.clone()),
        None => Ok(response.data.into_json().unwrap()),
    }
}

async fn offered(world: &World, issue: Uuid) -> Vec<String> {
    let data = gql_as_owner(world, format!("{{ issue(id: \"{issue}\") {{ moves }} }}"))
        .await
        .unwrap();
    serde_json::from_value(data["issue"]["moves"].clone()).unwrap()
}

#[tokio::test]
async fn the_board_offers_done_for_a_blocked_task_whose_cached_pull_request_merged() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(16));
    put_pull(&world, open_pull(17));
    let merged = task(&world, "blocked", Some(16)).await;
    let open = task(&world, "blocked", Some(17)).await;
    let without = task(&world, "blocked", None).await;
    world.engine.sync_pull_requests(None).await.unwrap();

    assert!(offered(&world, merged).await.contains(&"done".to_string()));
    assert!(!offered(&world, open).await.contains(&"done".to_string()));
    assert!(!offered(&world, without).await.contains(&"done".to_string()));
}

#[tokio::test]
async fn the_app_s_move_and_merge_record_the_person_who_made_them() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(18));
    put_pull(&world, merged_pull(19));
    let dragged = task(&world, "in_review", Some(18)).await;
    let pressed = task(&world, "in_review", Some(19)).await;
    let person = owner(&world).await;

    gql_as_owner(
        &world,
        format!("mutation {{ moveIssue(issueId: \"{dragged}\", status: \"done\") {{ status }} }}"),
    )
    .await
    .unwrap();
    assert_merge_recorded(&world, dragged).await;
    assert_eq!(done_event_actor(&world, dragged).await, Some(person));

    gql_as_owner(
        &world,
        format!("mutation {{ mergeIssue(issueId: \"{pressed}\") {{ status }} }}"),
    )
    .await
    .unwrap();
    assert_merge_recorded(&world, pressed).await;
    assert_eq!(done_event_actor(&world, pressed).await, Some(person));
}

#[tokio::test]
async fn the_app_s_move_shows_the_refusal_for_an_open_pull_request() {
    let world = signed_in().await;
    put_pull(&world, open_pull(20));
    let issue = task(&world, "in_review", Some(20)).await;
    let key = get(&world, issue).await.issue_key;

    let refused = gql_as_owner(
        &world,
        format!("mutation {{ moveIssue(issueId: \"{issue}\", status: \"done\") {{ status }} }}"),
    )
    .await
    .unwrap_err();
    assert!(
        refused.contains(&format!(
            "Pull request #20 is still open on GitHub. Merge it there, or from Pull requests here, then move {key} to Done again."
        )),
        "{refused}"
    );
    assert_eq!(get(&world, issue).await.status, "in_review");
}
