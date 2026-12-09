//! Done-when 1 and 2 at the server: a move to Done from In review does what
//! the Merge button does, and is refused, with nothing written, while the
//! pull request is open or GitHub cannot be asked.

use super::*;

#[tokio::test]
async fn a_move_to_done_records_a_merged_pull_request_as_merge_does() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(1));
    let dragged = task(&world, "in_review", Some(1)).await;
    let person = owner(&world).await;

    let moved = move_to_done(&world, dragged, Some(person)).await.unwrap();
    assert_eq!(moved.status, "done");
    assert_merge_recorded(&world, dragged).await;
    assert_eq!(done_event_actor(&world, dragged).await, Some(person));
    assert!(reads_of(&world, 1) > 0, "the move asked GitHub");

    // The Merge button leaves the same record.
    put_pull(&world, merged_pull(2));
    let pressed = task(&world, "in_review", Some(2)).await;
    world.engine.merge_issue(pressed).await.unwrap();
    assert_merge_recorded(&world, pressed).await;
}

#[tokio::test]
async fn a_move_to_done_is_refused_while_the_pull_request_is_open() {
    let world = signed_in().await;
    put_pull(&world, open_pull(7));
    let issue = task(&world, "in_review", Some(7)).await;
    let key = get(&world, issue).await.issue_key;
    let jobs_before = jobs(&world).await.len();

    let refused = move_to_done(&world, issue, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        format!(
            "Pull request #7 is still open on GitHub. Merge it there, or from Pull requests here, then move {key} to Done again."
        )
    );
    assert_nothing_written(&world, issue, "in_review", jobs_before).await;
}

#[tokio::test]
async fn a_pull_request_closed_without_merging_says_so() {
    let world = signed_in().await;
    let mut closed = open_pull(8);
    closed["state"] = json!("closed");
    closed["closed_at"] = json!(MERGED_AT);
    put_pull(&world, closed);
    let issue = task(&world, "in_review", Some(8)).await;
    let key = get(&world, issue).await.issue_key;
    let jobs_before = jobs(&world).await.len();

    let refused = move_to_done(&world, issue, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        format!(
            "Pull request #8 was closed without merging. Reopen and merge it, or abandon {key}."
        )
    );
    assert_nothing_written(&world, issue, "in_review", jobs_before).await;
}

#[tokio::test]
async fn a_move_to_done_is_refused_when_github_cannot_be_asked() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(9));
    world.fake.lock().unwrap().broken.push(9);
    let issue = task(&world, "in_review", Some(9)).await;
    let key = get(&world, issue).await.issue_key;
    let jobs_before = jobs(&world).await.len();

    let refused = move_to_done(&world, issue, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.starts_with(&format!(
            "GitHub could not be asked about pull request #9, so {key} was not moved: "
        )),
        "{refused}"
    );
    assert_nothing_written(&world, issue, "in_review", jobs_before).await;
}

#[tokio::test]
async fn the_merge_button_reads_github_through_the_engine_with_a_persons_token() {
    // No GitHub App is stored: the person's token is enough to read the merge.
    let world = signed_in().await;
    put_pull(&world, merged_pull(3));
    let issue = task(&world, "in_review", Some(3)).await;

    world.engine.merge_issue(issue).await.unwrap();
    assert_merge_recorded(&world, issue).await;
    assert_eq!(reads_of(&world, 3), 1);
}

#[tokio::test]
async fn a_task_without_a_repository_moved_to_done_is_closed_with_its_time() {
    let world = signed_in().await;
    let issue = repo_less_task(&world, "in_review").await;

    let moved = move_to_done(&world, issue, None).await.unwrap();
    assert_eq!(moved.status, "done");
    assert!(moved.merged_at.is_some(), "a finish dates the cost");
    assert!(comments(&world, issue)
        .await
        .iter()
        .any(|body| body.starts_with("Closed. This task has no repository")));
}

#[tokio::test]
async fn a_task_with_nothing_published_cannot_be_moved_to_done() {
    let world = signed_in().await;
    let issue = task(&world, "in_review", None).await;

    let refused = move_to_done(&world, issue, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("nothing was published on this task, so there is nothing to merge yet"),
        "{refused}"
    );
    let task = get(&world, issue).await;
    assert_eq!(task.status, "in_review");
    assert_eq!(task.merged_at, None);
}

#[tokio::test]
async fn moving_a_done_task_to_done_again_is_not_an_error() {
    let world = signed_in().await;
    put_pull(&world, merged_pull(4));
    let issue = task(&world, "in_review", Some(4)).await;
    world.engine.merge_issue(issue).await.unwrap();

    let again = world.engine.merge_issue(issue).await.unwrap();
    assert_eq!(again.status, "done");
    assert_eq!(again.merged_at, Some(merged_time()));
}
