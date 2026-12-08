use super::*;

#[tokio::test]
async fn a_tasks_runs_are_summed_and_listed_with_their_agents_name() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    assert_eq!(
        runs.sums_of_issue(issue).await.unwrap(),
        (0, 0, 0, 0, 0, 0.0, 0.0)
    );
    assert_eq!(runs.newest_agent_and_status(issue).await.unwrap(), None);

    let failed = run(&db, issue, agent, 1, "failed", None).await;
    let live = run(&db, issue, agent, 2, "running", None).await;
    sqlx::query("update runs set tokens_in = 100, tokens_out = 20, model_turns = 3, started_at = '2026-12-01T10:01:00+00:00', finished_at = '2026-12-01T10:11:00+00:00' where id = ?")
        .bind(failed)
        .execute(&db.pool)
        .await
        .unwrap();

    let (count, failures, turns, _, tokens, _, minutes) = runs.sums_of_issue(issue).await.unwrap();
    assert_eq!((count, failures, turns, tokens), (2, 1, 3, 120));
    assert!(
        (minutes - 10.0).abs() < 0.01,
        "only the finished run has minutes"
    );

    let listed = runs.listed_of_issue(issue).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(
        (listed[0].0, listed[0].1.as_deref()),
        (live, Some("builder"))
    );
    assert_eq!(
        runs.live_with_agents(issue).await.unwrap(),
        [(live, Some("builder".to_string()))]
    );
    assert_eq!(
        runs.newest_agent_and_status(issue).await.unwrap(),
        Some((agent, "running".to_string()))
    );
}

#[tokio::test]
async fn a_workspace_reads_its_newest_runs_and_the_ones_that_ended_since() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let workspace: Uuid = sqlx::query_scalar("select workspace_id from issues where id = ?")
        .bind(issue)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let early = run(&db, issue, agent, 1, "succeeded", None).await;
    let late = run(&db, issue, agent, 2, "failed", None).await;
    run(&db, issue, agent, 3, "queued", None).await;
    for (id, minute) in [(early, 5), (late, 30)] {
        sqlx::query("update runs set finished_at = ? where id = ?")
            .bind(format!("2026-12-01T10:{minute:02}:00+00:00"))
            .bind(id)
            .execute(&db.pool)
            .await
            .unwrap();
    }

    assert_eq!(
        runs.recent_in_workspace(workspace, 2).await.unwrap().len(),
        2
    );
    assert!(runs
        .recent_in_workspace(Uuid::now_v7(), 10)
        .await
        .unwrap()
        .is_empty());

    let ended = runs
        .ended_since(workspace, "2026-12-01T10:10:00+00:00", 100)
        .await
        .unwrap();
    assert_eq!(
        ended.len(),
        1,
        "a queued run has not ended, and the early one ended before"
    );
    assert_eq!(
        (ended[0].0, ended[0].1.as_str(), ended[0].3.as_str()),
        (late, "TSK-1", "failed")
    );
}

#[tokio::test]
async fn events_are_read_after_a_position() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = run(&db, issue, agent, 1, "running", None).await;
    for line in ["one", "two", "three"] {
        runs.append_event(id, "stdout", line).await.unwrap();
    }

    let after: Vec<String> = runs
        .events_after(id, 1)
        .await
        .unwrap()
        .into_iter()
        .map(|event| event.payload)
        .collect();
    assert_eq!(after, ["two", "three"]);
    assert_eq!(runs.events_after(id, 0).await.unwrap().len(), 3);
}

#[tokio::test]
async fn sums_by_issue_groups_the_runs_of_each_task_and_leaves_out_a_task_without_any() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    assert!(runs.sums_by_issue(&[]).await.unwrap().is_empty());

    run(&db, issue, agent, 1, "failed", None).await;
    run(&db, issue, agent, 2, "succeeded", None).await;
    sqlx::query("update runs set model_turns = 2, tokens_in = 10, tokens_out = 5")
        .execute(&db.pool)
        .await
        .unwrap();

    let sums = runs.sums_by_issue(&[issue, Uuid::now_v7()]).await.unwrap();
    assert_eq!(sums.len(), 1, "a task without runs has no entry");
    assert_eq!(sums[0].0, issue);
    assert_eq!(sums[0].1, runs.sums_of_issue(issue).await.unwrap());
    assert_eq!((sums[0].1 .0, sums[0].1 .1, sums[0].1 .2), (2, 1, 4));
}

#[tokio::test]
async fn of_sub_tasks_lists_the_runs_of_a_parents_sub_tasks_newest_first() {
    let (db, parent, agent) = task().await;
    let child = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) select ?, workspace_id, 'TSK-2', 2, 'Child', 'todo', created_at, updated_at from issues where id = ?")
        .bind(child).bind(parent).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issue_links (issue_id, linked_id, kind, position, created_at) values (?, ?, 'part_of', 0, '2026-12-01T09:00:00+00:00')")
        .bind(child).bind(parent).execute(&db.pool).await.unwrap();
    let runs = RunService::new(&db);
    assert!(runs.of_sub_tasks(parent).await.unwrap().is_empty());

    run(&db, parent, agent, 1, "succeeded", None).await;
    let old = run(&db, child, agent, 2, "failed", None).await;
    let new = run(&db, child, agent, 3, "succeeded", None).await;

    let listed: Vec<Uuid> = runs
        .of_sub_tasks(parent)
        .await
        .unwrap()
        .iter()
        .map(|run| run.id)
        .collect();
    assert_eq!(
        listed,
        [new, old],
        "the parent's own run is not a sub-task's"
    );
    assert!(runs.of_sub_tasks(child).await.unwrap().is_empty());
}
