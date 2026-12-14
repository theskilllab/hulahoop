//! A task with a repository, no pull request and nothing published closes
//! on a move to Done: dated with `merged_at`, nothing landed, a server
//! comment saying there was nothing to merge. A queued or running run
//! refuses the close, so work in flight is not orphaned.

use super::*;
use hulahoop_core::workflow::DEFAULT_SOURCE;

/// The server comment the close leaves on the task.
const CLOSED: &str = "Closed. Nothing was published on this task, so there is nothing to merge.";

/// What the close leaves: Done with a date and no revision, the comment,
/// the usual cleanup and no landing, the base where it was, GitHub unread.
async fn assert_closed(world: &World, issue: Uuid) {
    let task = get(world, issue).await;
    assert_eq!(task.status, "done");
    assert!(task.merged_at.is_some(), "a finish dates the cost");
    assert_eq!(task.merge_revision, None);
    assert_eq!(comments(world, issue).await, vec![CLOSED.to_string()]);
    let kinds = jobs(world).await;
    assert!(kinds.iter().any(|kind| kind == "cleanup"), "{kinds:?}");
    assert!(
        !kinds.iter().any(|kind| kind == "land" || kind == "fetch"),
        "{kinds:?}"
    );
    assert_eq!(base_of(world).await.as_deref(), Some(OLD_BASE));
    assert!(world.fake.lock().unwrap().pull_reads.is_empty());
}

#[tokio::test]
async fn a_task_with_no_run_moved_to_done_is_closed() {
    let world = signed_in().await;
    let issue = task(&world, "in_review", None).await;
    let person = owner(&world).await;

    let moved = move_to_done(&world, issue, Some(person)).await.unwrap();
    assert_eq!(moved.status, "done");
    assert_closed(&world, issue).await;
    assert_eq!(done_event_actor(&world, issue).await, Some(person));
}

#[tokio::test]
async fn a_backlog_task_closes_when_the_document_declares_it() {
    let world = signed_in().await;
    let refused = task(&world, "backlog", None).await;
    let jobs_before = jobs(&world).await.len();
    assert!(move_to_done(&world, refused, None).await.is_err());
    assert_nothing_written(&world, refused, "backlog", jobs_before).await;

    let declared = DEFAULT_SOURCE.replace(
        "Next: To do\n\nWork you still",
        "Next: To do\nNext: Done\n\nWork you still",
    );
    assert_ne!(declared, DEFAULT_SOURCE);
    world
        .engine
        .set_workflow(world.workspace, &declared)
        .await
        .unwrap();
    let issue = task(&world, "backlog", None).await;

    move_to_done(&world, issue, None).await.unwrap();
    assert_closed(&world, issue).await;
}

#[tokio::test]
async fn a_task_whose_runs_published_nothing_closes_too() {
    let world = signed_in().await;
    let issue = task(&world, "in_review", None).await;
    world.run(issue, "succeeded").await;
    world.run(issue, "failed").await;

    move_to_done(&world, issue, None).await.unwrap();
    assert_closed(&world, issue).await;
}

#[tokio::test]
async fn merge_on_a_task_with_nothing_published_closes_it() {
    let world = signed_in().await;
    let issue = task(&world, "in_review", None).await;

    world.engine.merge_issue(issue).await.unwrap();
    assert_closed(&world, issue).await;
}

#[tokio::test]
async fn a_queued_or_running_run_refuses_the_close() {
    for state in ["queued", "running"] {
        let world = signed_in().await;
        let issue = task(&world, "in_review", None).await;
        world.run(issue, state).await;
        let key = get(&world, issue).await.issue_key;
        let jobs_before = jobs(&world).await.len();

        let refused = move_to_done(&world, issue, None)
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(
            refused,
            format!(
                "{key} has a run that is {state}. Cancel it or let it finish, then move the task."
            )
        );
        assert_nothing_written(&world, issue, "in_review", jobs_before).await;
    }
}
