//! Paths of the task fields and reads where a query written another way
//! could quietly answer differently: an empty maximum, an absent revision,
//! each list filter alone, and the newest event of a kind.

use super::*;
use crate::model::Issue;
use std::collections::BTreeMap;

/// A status event for `issue` entering `to`, at a stored time of our choosing.
async fn event(db: &Db, issue: Uuid, to: &str, at: &str) {
    event_as(db, Uuid::now_v7(), issue, to, at).await;
}

async fn event_as(db: &Db, id: Uuid, issue: Uuid, to: &str, at: &str) {
    sqlx::query("insert into issue_events (id, issue_id, kind, from_status, to_status, created_at) values (?,?,'status','todo',?,?)")
        .bind(id).bind(issue).bind(to).bind(at)
        .execute(&db.pool).await.unwrap();
}

/// A run of `issue` in `status`, under an agent of its own.
async fn run(db: &Db, workspace: Uuid, issue: Uuid, status: &str) {
    let (agent, now) = (Uuid::now_v7(), now_rfc3339());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(&now).bind(&now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp',?,'model-x',?)")
        .bind(Uuid::now_v7()).bind(issue).bind(agent).bind(status).bind(&now).execute(&db.pool).await.unwrap();
}

async fn project_of(db: &Db, repo: Uuid) -> Uuid {
    RepoService::new(db).get(repo).await.unwrap().project_id
}

#[tokio::test]
async fn the_highest_number_is_none_where_no_task_counts() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let project = project_of(&db, repo).await;
    file(&db, workspace, Some(project), 3, "In the project").await;

    assert_eq!(
        issues.highest_number(workspace, None).await.unwrap(),
        None,
        "a task in a project does not count for the workspace's own numbers"
    );
    assert_eq!(
        issues
            .highest_number(Uuid::now_v7(), Some(Uuid::now_v7()))
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_merge_without_a_revision_keeps_the_one_stored() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = file(&db, workspace, None, 1, "Work").await;

    issues
        .set_merged(id, Some("abc123"), "2026-12-01T10:00:00+00:00")
        .await
        .unwrap();
    issues
        .set_merged(id, None, "2026-12-01T11:00:00+00:00")
        .await
        .unwrap();

    let merged = issues.get(id).await.unwrap();
    assert_eq!(merged.merge_revision.as_deref(), Some("abc123"));
    assert!(merged.merged_at.is_some());
}

#[tokio::test]
async fn each_list_filter_works_alone() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let project = project_of(&db, repo).await;
    let marked = file(&db, workspace, None, 1, "Marked").await;
    let unmarked = file(&db, workspace, Some(project), 2, "Unmarked").await;
    let todo = file(&db, workspace, None, 3, "To do").await;
    issues.set_ready(marked, true).await.unwrap();
    issues
        .set_status(todo, "todo", None, "2026-12-01T10:00:00+00:00")
        .await
        .unwrap();
    let ids = |list: Vec<Issue>| -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = list.iter().map(|i| i.id).collect();
        ids.sort();
        ids
    };

    let ready = issues
        .list(workspace, None, None, false, false, Some(true))
        .await
        .unwrap();
    assert_eq!(ids(ready), [marked]);
    let not_ready = issues
        .list(workspace, None, None, false, false, Some(false))
        .await
        .unwrap();
    assert_eq!(
        ids(not_ready),
        [unmarked],
        "the marker means nothing outside the backlog"
    );
    let in_todo = issues
        .list(workspace, None, Some("todo"), false, false, None)
        .await
        .unwrap();
    assert_eq!(ids(in_todo), [todo]);
    let in_project = issues
        .list(workspace, Some(project), None, false, false, None)
        .await
        .unwrap();
    assert_eq!(ids(in_project), [unmarked]);
    assert!(issues.any_ready(workspace).await.unwrap());
}

#[tokio::test]
async fn finished_tasks_are_counted_by_project_by_none_or_both() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let project = project_of(&db, repo).await;
    for (number, home) in [(1, Some(project)), (2, Some(project)), (3, None)] {
        let id = file(&db, workspace, home, number, "Finished").await;
        issues
            .set_status(id, "cancelled", None, "2026-12-01T10:00:00+00:00")
            .await
            .unwrap();
    }
    file(&db, workspace, Some(project), 4, "Open").await;

    let count = |projects: Vec<Uuid>, none: bool| {
        let issues = &issues;
        async move {
            issues
                .finished_count(workspace, &projects, none)
                .await
                .unwrap()
        }
    };
    assert_eq!(count(vec![], false).await, 3, "neither: all of them");
    assert_eq!(count(vec![project], false).await, 2, "projects only");
    assert_eq!(count(vec![], true).await, 1, "no project only");
    assert_eq!(count(vec![project, Uuid::now_v7()], true).await, 3, "both");
}

#[tokio::test]
async fn waiting_and_ready_carry_the_newest_matching_event() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let blocked = task(&db, workspace, None, 1, "blocked").await;
    let quiet = task(&db, workspace, None, 2, "blocked").await;
    let reviewing = task(&db, workspace, None, 3, "in_review").await;
    let running = task(&db, workspace, None, 4, "in_review").await;
    event(&db, blocked, "blocked", "2026-12-01T10:00:00+00:00").await;
    event(&db, blocked, "blocked", "2026-12-03T10:00:00+00:00").await;
    event(&db, blocked, "in_review", "2026-12-04T10:00:00+00:00").await;
    event(&db, reviewing, "in_review", "2026-12-02T10:00:00+00:00").await;
    event(&db, reviewing, "in_review", "2026-12-05T10:00:00+00:00").await;
    event(&db, reviewing, "blocked", "2026-12-06T10:00:00+00:00").await;
    for id in [reviewing, running] {
        issues.set_pull_request(id, 7, None, None).await.unwrap();
    }
    run(&db, workspace, running, "queued").await;

    let waiting: BTreeMap<Uuid, Option<String>> = issues
        .waiting_on_a_person(workspace, 100)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.1, row.4))
        .collect();
    assert_eq!(
        waiting,
        BTreeMap::from([
            (blocked, Some("2026-12-03T10:00:00+00:00".to_string())),
            (quiet, None),
        ])
    );

    let ready = issues.ready_for_review(workspace, 100).await.unwrap();
    assert_eq!(ready.len(), 1, "a task with a queued run is left out");
    assert_eq!(
        (ready[0].1, ready[0].5.as_deref()),
        (reviewing, Some("2026-12-05T10:00:00+00:00"))
    );
}

#[tokio::test]
async fn moves_at_the_same_time_come_in_the_order_they_were_written() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let at = "2026-12-01T10:00:00+00:00";
    let mut written = Vec::new();
    for number in 1..=3 {
        let id = task(&db, workspace, None, number, "todo").await;
        written.push(id);
    }
    // The events are written newest id first, so only the order they were
    // written in, not their ids, gives the expected order.
    let mut ids: Vec<Uuid> = (0..3).map(|_| Uuid::now_v7()).collect();
    ids.reverse();
    for (id, issue) in ids.into_iter().zip(written.iter().rev()) {
        event_as(&db, id, *issue, "in_progress", at).await;
    }

    let moved: Vec<Uuid> = issues
        .moved_since(workspace, "2026-11-30T00:00:00Z", 2)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.1)
        .collect();
    assert_eq!(moved, [written[2], written[1]]);
}
