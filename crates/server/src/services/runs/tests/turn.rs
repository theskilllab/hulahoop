use super::*;

/// A repository in a new project of the task's workspace.
async fn repo(db: &Db, issue: Uuid, name: &str) -> Uuid {
    let (project, id) = (Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into projects (id, workspace_id, name, created_at) select ?, workspace_id, ?, ? from issues where id = ?")
        .bind(project).bind(name).bind(now).bind(issue).execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,?,'/tmp/repo','1',?)")
        .bind(id).bind(project).bind(name).bind(now).execute(&db.pool).await.unwrap();
    id
}

/// A second agent in the task's workspace, the one a task is returned to.
async fn planner(db: &Db, issue: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) select ?, workspace_id, 'planner','pi','model-x', created_at, created_at from issues where id = ?")
        .bind(id).bind(issue).execute(&db.pool).await.unwrap();
    id
}

#[tokio::test]
async fn a_turn_ends_one_way_so_a_verdict_and_a_question_replace_each_other() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = run(&db, issue, agent, 1, "running", None).await;
    assert!(runs.turn_result(id).await.unwrap().is_none());

    runs.record_commit_title(id, "Add the thing").await.unwrap();
    runs.record_verdict(id, "approve").await.unwrap();
    let judged = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(judged.verdict.as_deref(), Some("approve"));
    assert_eq!(judged.commit_title.as_deref(), Some("Add the thing"));

    runs.record_question(id, "Which database?").await.unwrap();
    let asked = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(
        (asked.verdict, asked.question.as_deref()),
        (None, Some("Which database?"))
    );

    runs.record_verdict(id, "request_changes").await.unwrap();
    let last = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(
        (last.verdict.as_deref(), last.question),
        (Some("request_changes"), None)
    );
    assert_eq!(
        last.commit_title.as_deref(),
        Some("Add the thing"),
        "the title is its own"
    );
}

#[tokio::test]
async fn notes_are_counted_and_a_repository_choice_is_replaced() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = run(&db, issue, agent, 1, "running", None).await;
    assert_eq!(runs.notes_saved(id).await.unwrap(), 0);
    runs.count_note(id).await.unwrap();
    runs.count_note(id).await.unwrap();
    assert_eq!(runs.notes_saved(id).await.unwrap(), 2);

    let (first, second) = (repo(&db, issue, "api").await, repo(&db, issue, "web").await);
    runs.record_repo_choice(id, first, "it holds the API", Some("[]".into()))
        .await
        .unwrap();
    runs.record_repo_choice(id, second, "on reflection", None)
        .await
        .unwrap();
    let chosen = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(chosen.repo_id, Some(second));
    assert_eq!(chosen.repo_reason.as_deref(), Some("on reflection"));
    assert_eq!(chosen.split, None);
    assert_eq!(
        runs.notes_saved(id).await.unwrap(),
        2,
        "the count is untouched"
    );
}

#[tokio::test]
async fn events_are_numbered_in_order_and_the_transcript_reads_only_prompt_and_output() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = run(&db, issue, agent, 1, "running", None).await;

    runs.append_event(id, "prompt", "do the work")
        .await
        .unwrap();
    runs.append_event(id, "resources", "{}").await.unwrap();
    runs.append_event(id, "stdout", "working").await.unwrap();

    let events = runs.transcript_events(id).await.unwrap();
    assert_eq!(
        events,
        [
            (1, "prompt".to_string(), "do the work".to_string()),
            (3, "stdout".to_string(), "working".to_string())
        ]
    );
    assert!(runs
        .transcript_events(Uuid::now_v7())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_return_and_a_verdict_or_a_question_replace_each_other() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = run(&db, issue, agent, 1, "running", None).await;
    let earlier = planner(&db, issue).await;

    runs.record_verdict(id, "done").await.unwrap();
    runs.record_return(id, earlier, "The plan misses the export.")
        .await
        .unwrap();
    let returned = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(
        (
            returned.verdict,
            returned.question,
            returned.return_to,
            returned.return_reason.as_deref()
        ),
        (
            None,
            None,
            Some(earlier),
            Some("The plan misses the export.")
        )
    );

    runs.record_verdict(id, "done").await.unwrap();
    let judged = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(
        (
            judged.verdict.as_deref(),
            judged.return_to,
            judged.return_reason
        ),
        (Some("done"), None, None)
    );

    runs.record_question(id, "Which database?").await.unwrap();
    runs.record_return(id, earlier, "The tests are stale.")
        .await
        .unwrap();
    let returned = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(
        (returned.question, returned.return_reason.as_deref()),
        (None, Some("The tests are stale."))
    );

    runs.record_question(id, "Which database?").await.unwrap();
    let asked = runs.turn_result(id).await.unwrap().unwrap();
    assert_eq!(
        (
            asked.question.as_deref(),
            asked.return_to,
            asked.return_reason
        ),
        (Some("Which database?"), None, None)
    );
}

/// `returned_before` reads only the newest succeeded run before the given
/// one: a retried target still reads the return, a later round does not.
#[tokio::test]
async fn a_return_is_read_from_the_newest_succeeded_run_before() {
    let (db, issue, returner) = task().await;
    let runs = RunService::new(&db);
    let target = planner(&db, issue).await;

    let returning = run(&db, issue, returner, 1, "succeeded", None).await;
    runs.record_return(returning, target, "The plan misses the export.")
        .await
        .unwrap();
    let failed = run(&db, issue, target, 2, "failed", None).await;
    let retried = run(&db, issue, target, 3, "running", None).await;

    let read = runs
        .returned_before(issue, retried, target)
        .await
        .unwrap()
        .expect("the retried target reads the return");
    assert_eq!(
        (read.by, read.reason.as_str()),
        (returner, "The plan misses the export.")
    );
    assert!(runs
        .returned_before(issue, failed, returner)
        .await
        .unwrap()
        .is_none());

    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(retried)
        .execute(&db.pool)
        .await
        .unwrap();
    let later = run(&db, issue, target, 4, "running", None).await;
    assert!(runs
        .returned_before(issue, later, target)
        .await
        .unwrap()
        .is_none());
}
