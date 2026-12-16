use super::*;
use crate::capacity::reason::Wait;
use crate::services::runs::{QueuedTask, Resources};
use crate::services::IssueLinkService;

/// A second task in the workspace of `like`.
async fn another_task(db: &Db, like: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) select ?, workspace_id, 'TSK-2', 2, 'Other', status, created_at, updated_at from issues where id = ?")
        .bind(id)
        .bind(like)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn measure(db: &Db, id: Uuid, memory: i64, finished_minute: u8) {
    RunService::new(db)
        .record_resources(
            id,
            Resources {
                peak_memory_bytes: Some(memory),
                cpu_cores: Some(1.5),
                disk_growth_bytes: Some(-10),
                resource_scope: Some("tree"),
                peak_process_bytes: None,
                cores_allowed: Some(0.5),
            },
        )
        .await
        .unwrap();
    sqlx::query("update runs set finished_at = ? where id = ?")
        .bind(format!("2026-12-01T11:{finished_minute:02}:00+00:00"))
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_queued_run_is_claimed_once() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let older = run(&db, issue, agent, 1, "queued", None).await;
    // A task has at most one live run, and the table enforces it.
    let other = another_task(&db, issue).await;
    run(&db, other, agent, 2, "queued", None).await;
    assert_eq!(
        runs.oldest_queued().await.unwrap().map(|run| run.id),
        Some(older)
    );
    assert_eq!(runs.queued().await.unwrap().len(), 2);
    assert_eq!(runs.going_and_waiting().await.unwrap(), (0, 2));

    assert!(runs.claim(older, "runner-a").await.unwrap());
    assert!(
        !runs.claim(older, "runner-b").await.unwrap(),
        "it is no longer queued"
    );

    let claimed = runs.get(older).await.unwrap();
    assert_eq!(claimed.status, "running");
    assert!(claimed.started_at.is_some());
    assert_eq!(runs.running_on("runner-a").await.unwrap(), 1);
    assert_eq!(runs.running_on("runner-b").await.unwrap(), 0);
    assert_eq!(runs.tasks_with_a_running_run().await.unwrap(), [issue]);
    assert_eq!(runs.going_and_waiting().await.unwrap(), (1, 1));
}

/// The runs a runner has going, by the table: not another runner's, and not
/// a queued one.
#[tokio::test]
async fn running_on_runner_lists_the_runs_a_runner_has_going() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let on_a = run(&db, issue, agent, 1, "queued", None).await;
    let other = another_task(&db, issue).await;
    let on_b = run(&db, other, agent, 2, "queued", None).await;
    let third = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) select ?, workspace_id, 'TSK-3', 3, 'Third', status, created_at, updated_at from issues where id = ?")
        .bind(third)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();
    let waiting = run(&db, third, agent, 3, "queued", None).await;
    assert!(runs.claim(on_a, "runner-a").await.unwrap());
    assert!(runs.claim(on_b, "runner-b").await.unwrap());

    let ids = |list: Vec<Run>| list.into_iter().map(|run| run.id).collect::<Vec<_>>();
    assert_eq!(
        ids(runs.running_on_runner("runner-a").await.unwrap()),
        [on_a]
    );
    assert_eq!(
        ids(runs.running_on_runner("runner-b").await.unwrap()),
        [on_b]
    );
    assert!(runs.running_on_runner("runner-c").await.unwrap().is_empty());
    assert_eq!(runs.get(waiting).await.unwrap().status, "queued");
}

#[tokio::test]
async fn a_wait_reason_is_only_for_queued_runs_and_a_claim_clears_it() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let queued = run(&db, issue, agent, 1, "queued", None).await;
    let finished = run(&db, issue, agent, 2, "succeeded", None).await;

    let no_room = Wait {
        reason: "no room".to_string(),
        detail: None,
    };
    runs.set_wait(queued, &no_room).await.unwrap();
    runs.set_wait(finished, &no_room).await.unwrap();
    assert_eq!(
        runs.get(queued).await.unwrap().wait_reason.as_deref(),
        Some("no room")
    );
    assert_eq!(runs.get(finished).await.unwrap().wait_reason, None);

    runs.set_wait_reason_for_all("paused").await.unwrap();
    assert_eq!(
        runs.get(queued).await.unwrap().wait_reason.as_deref(),
        Some("paused")
    );
    assert_eq!(runs.get(finished).await.unwrap().wait_reason, None);

    let tasks = runs.queued_tasks().await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        (tasks[0].run_id, tasks[0].issue_key.as_str()),
        (queued, "TSK-1")
    );
    assert_eq!(tasks[0].target_date, None);

    runs.claim(queued, "runner-a").await.unwrap();
    assert_eq!(runs.get(queued).await.unwrap().wait_reason, None);
}

#[tokio::test]
async fn measures_are_cleaned_as_they_are_stored_and_read_back_newest_first() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let first = run(&db, issue, agent, 1, "succeeded", None).await;
    let second = run(&db, issue, agent, 2, "succeeded", None).await;
    measure(&db, first, 100, 1).await;
    measure(&db, second, 200, 2).await;

    let history = runs
        .measured_history(None, Some(agent), false, false, 20)
        .await
        .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(
        history[0],
        (200, 1.5, 0, None, None),
        "growth below zero is none, and half a core is no allowance"
    );
    assert_eq!(
        runs.measured_history(None, None, true, false, 20)
            .await
            .unwrap()
            .len(),
        1,
        "only the task's later turn"
    );
    assert_eq!(
        runs.measured_history(None, None, false, false, 1)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(runs
        .measured_history(Some(Uuid::now_v7()), None, false, false, 20)
        .await
        .unwrap()
        .is_empty());

    let later = runs.get(second).await.unwrap();
    assert_eq!(
        runs.previous_created_at(&later).await.unwrap().as_deref(),
        Some("2026-12-01T10:01:00+00:00")
    );
    let earlier = runs.get(first).await.unwrap();
    assert_eq!(runs.previous_created_at(&earlier).await.unwrap(), None);
}

#[tokio::test]
async fn a_measure_with_an_unknown_scope_is_not_history() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = run(&db, issue, agent, 1, "succeeded", None).await;
    measure(&db, id, 100, 1).await;
    runs.record_resources(
        id,
        Resources {
            peak_memory_bytes: None,
            cpu_cores: None,
            disk_growth_bytes: None,
            resource_scope: Some("guess"),
            peak_process_bytes: None,
            cores_allowed: None,
        },
    )
    .await
    .unwrap();

    assert!(runs
        .measured_history(None, None, false, false, 20)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        runs.get(id).await.unwrap().peak_memory_bytes,
        Some(100),
        "a measure not sent keeps what was there"
    );
}

/// The unfinished commit the run `id` would carry on from.
async fn before(db: &Db, id: Uuid) -> Option<String> {
    let run = RunService::new(db).get(id).await.unwrap();
    RunService::new(db).unfinished_before(&run).await.unwrap()
}

/// What a failed attempt changed is handed to the next attempt only when
/// that attempt is the run just before it, by the same agent, and failed or
/// ran out of time with something to show.
#[tokio::test]
async fn only_the_same_agents_failed_attempt_just_before_is_carried_on_from() {
    let (db, issue, agent) = task().await;
    let first = run(&db, issue, agent, 1, "failed", Some("abc")).await;
    assert_eq!(before(&db, first).await, None, "nothing ran before it");
    let second = run(&db, issue, agent, 2, "timed_out", Some("def")).await;
    assert_eq!(before(&db, second).await.as_deref(), Some("abc"));
    let third = run(&db, issue, agent, 3, "cancelled", Some("ghi")).await;
    assert_eq!(before(&db, third).await.as_deref(), Some("def"));
    let fourth = run(&db, issue, agent, 4, "failed", None).await;
    assert_eq!(
        before(&db, fourth).await,
        None,
        "a cancelled run is not carried on from"
    );
    let fifth = run(&db, issue, agent, 5, "succeeded", Some("jkl")).await;
    assert_eq!(
        before(&db, fifth).await,
        None,
        "the failed run changed nothing"
    );
    let sixth = run(&db, issue, agent, 6, "failed", Some("mno")).await;
    assert_eq!(
        before(&db, sixth).await,
        None,
        "the run before it succeeded"
    );

    // Another agent's failed attempt is not this agent's unfinished work.
    let other = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) select ?, workspace_id, 'reviewer', adapter, model, created_at, updated_at from agents where id = ?")
        .bind(other)
        .bind(agent)
        .execute(&db.pool)
        .await
        .unwrap();
    let seventh = run(&db, issue, other, 7, "queued", None).await;
    assert_eq!(before(&db, seventh).await, None);
}

/// Files a task under `parent` with `status` and `priority`.
async fn sub_task(db: &Db, parent: Uuid, number: i64, status: &str, priority: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, priority, created_at, updated_at) select ?, workspace_id, ?, ?, 'Part', ?, ?, created_at, updated_at from issues where id = ?")
        .bind(id).bind(format!("TSK-{number}")).bind(number).bind(status).bind(priority).bind(parent)
        .execute(&db.pool).await.unwrap();
    IssueLinkService::new(db)
        .place_under(id, parent, "2026-12-01T12:00:00+00:00")
        .await
        .unwrap();
    id
}

/// A queued sub-task carries its parent's priority and whether its family is
/// underway; a task with no parent carries neither.
#[tokio::test]
async fn a_queued_sub_task_carries_its_parents_priority_and_its_family() {
    let (db, parent, agent) = task().await;
    sqlx::query("update issues set priority = 'low' where id = ?")
        .bind(parent)
        .execute(&db.pool)
        .await
        .unwrap();
    let next = sub_task(&db, parent, 3, "todo", "high").await;
    let alone = another_task(&db, parent).await;
    let next_run = run(&db, next, agent, 1, "queued", None).await;
    let alone_run = run(&db, alone, agent, 2, "queued", None).await;
    let runs = RunService::new(&db);

    let find = |tasks: &[QueuedTask], id: Uuid| {
        let task = tasks.iter().find(|task| task.run_id == id).unwrap();
        (
            task.priority.clone(),
            task.parent_priority.clone(),
            task.family_underway,
        )
    };
    let tasks = runs.queued_tasks().await.unwrap();
    assert_eq!(
        find(&tasks, next_run),
        ("high".to_string(), Some("low".to_string()), false),
        "its own queued run does not make the family underway"
    );
    assert_eq!(find(&tasks, alone_run).1, None);
    assert!(!find(&tasks, alone_run).2);

    sub_task(&db, parent, 4, "done", "medium").await;
    let tasks = runs.queued_tasks().await.unwrap();
    assert!(find(&tasks, next_run).2, "a Done sibling");
    assert!(!find(&tasks, alone_run).2);
}
