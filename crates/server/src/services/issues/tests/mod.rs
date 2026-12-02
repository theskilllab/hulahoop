use super::*;
use crate::db::now_rfc3339;
use crate::services::comments::NewComment;
use crate::services::projects::NewProject;
use crate::services::repos::NewRepo;
use crate::services::testing::TestDb;
use crate::services::{CommentService, ProjectService, RepoService};
use crate::tenancy::PROJECT_COLORS;

/// An empty database with one repository.
async fn repository() -> (TestDb, Uuid, Uuid) {
    let (db, workspace_id) = TestDb::new("issues").await;
    let project_id = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id: project_id,
            workspace_id,
            name: "Bali",
            prefix: "BAL",
            color: PROJECT_COLORS[0],
        },
    )
    .await
    .unwrap();
    let repo = RepoService::create_in(
        &mut tx,
        NewRepo {
            project_id,
            name: "app",
            remote_url: "https://github.com/example/thing",
            vcs: "jj",
            base_bookmark: "main",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (db, workspace_id, repo)
}

/// A task in `status`, in the repository when one is given.
async fn task(db: &Db, workspace: Uuid, repo: Option<Uuid>, number: i64, status: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,?,?,?,'Task',?,?,?)")
        .bind(id).bind(workspace).bind(repo).bind(format!("TSK-{number}")).bind(number).bind(status).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    id
}

#[tokio::test]
async fn a_blocked_task_remembers_where_it_was() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "in_progress").await;

    issues
        .set_status(
            id,
            "blocked",
            Some("in_progress".into()),
            "2026-12-01T10:00:00+00:00",
        )
        .await
        .unwrap();
    let blocked = issues.get(id).await.unwrap();
    assert_eq!(blocked.status, "blocked");
    assert_eq!(
        blocked.status_before_blocked.as_deref(),
        Some("in_progress")
    );

    issues
        .set_status(id, "in_progress", None, "2026-12-01T11:00:00+00:00")
        .await
        .unwrap();
    let resumed = issues.get(id).await.unwrap();
    assert_eq!(resumed.status, "in_progress");
    assert_eq!(resumed.status_before_blocked, None);
    assert!(issues.find(Uuid::now_v7()).await.unwrap().is_none());
}

#[tokio::test]
async fn a_round_of_turns_starts_clean_and_a_refund_never_goes_below_zero() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "in_progress").await;
    let agent = Uuid::now_v7();

    issues
        .start_turns(id, r#"["Developer","Reviewer"]"#)
        .await
        .unwrap();
    issues
        .set_turn_served(id, &format!(r#"["{agent}"]"#))
        .await
        .unwrap();
    let mut tx = db.pool.begin().await.unwrap();
    IssueService::count_run_in(&mut tx, id, 1, agent, true)
        .await
        .unwrap();
    IssueService::count_run_in(&mut tx, id, 2, agent, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let after = issues.get(id).await.unwrap();
    assert_eq!(after.turn_queue, r#"["Developer","Reviewer"]"#);
    assert_eq!(
        (after.run_count, after.attempt, after.turns_used),
        (2, 2, 1),
        "one of the two runs spent a turn"
    );
    assert_eq!(
        after.assignee_id.as_deref(),
        Some(agent.to_string().as_str())
    );

    issues.refund_turn(id).await.unwrap();
    issues.refund_turn(id).await.unwrap();
    assert_eq!(issues.get(id).await.unwrap().turns_used, 0);

    issues
        .set_turn_queue(id, r#"["Reviewer","Developer"]"#)
        .await
        .unwrap();
    issues.clear_turn_served(id).await.unwrap();
    let rotated = issues.get(id).await.unwrap();
    assert_eq!(rotated.turn_queue, r#"["Reviewer","Developer"]"#);
    assert_eq!(rotated.turn_served, "[]");

    issues.start_turns(id, r#"["Architect"]"#).await.unwrap();
    assert_eq!(issues.get(id).await.unwrap().turns_used, 0);
}

#[tokio::test]
async fn a_question_is_pinned_and_unpinned_and_a_pull_request_recorded() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "in_progress").await;
    let question = CommentService::new(&db)
        .add(NewComment {
            issue_id: id,
            author_type: "agent",
            author_id: None,
            body: "Which database?",
            pinned: true,
            run_id: None,
        })
        .await
        .unwrap();

    issues.pin_comment(id, question).await.unwrap();
    assert_eq!(
        issues.get(id).await.unwrap().pinned_comment_id,
        Some(question)
    );
    issues.unpin_comment(id).await.unwrap();
    assert_eq!(issues.get(id).await.unwrap().pinned_comment_id, None);

    issues
        .set_pull_request(
            id,
            42,
            Some("https://github.com/example/thing/pull/42"),
            Some("issue/x"),
        )
        .await
        .unwrap();
    let linked = issues.get(id).await.unwrap();
    assert_eq!(linked.pr_number, Some(42));
    assert_eq!(linked.pr_branch.as_deref(), Some("issue/x"));

    issues.clear_run_cap(id).await.unwrap();
    assert!(issues.get(id).await.unwrap().run_cap_cleared_at.is_some());
}

#[tokio::test]
async fn only_tasks_an_agent_could_be_working_count_as_workable() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let todo = task(&db, workspace, Some(repo), 1, "todo").await;
    let working = task(&db, workspace, Some(repo), 2, "in_progress").await;
    for (number, status) in [
        (3, "backlog"),
        (4, "blocked"),
        (5, "in_review"),
        (6, "done"),
    ] {
        task(&db, workspace, Some(repo), number, status).await;
    }
    task(&db, workspace, None, 7, "todo").await;

    let mut workable = issues.workable_in_repo(repo).await.unwrap();
    workable.sort();
    let mut expected = vec![todo, working];
    expected.sort();
    assert_eq!(workable, expected);
}
