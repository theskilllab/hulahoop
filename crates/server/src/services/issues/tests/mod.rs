use super::*;
use crate::db::now_rfc3339;
use crate::services::comments::NewComment;
use crate::services::projects::NewProject;
use crate::services::repos::NewRepo;
use crate::services::testing::TestDb;
use crate::services::{
    CommentService, IssueLinkService, MemoryService, ProjectService, RepoService,
};
use crate::tenancy::PROJECT_COLORS;
use sea_orm::TransactionTrait;

mod finish;
mod reads;
mod rows;
mod workflow;

/// An empty database with one repository.
async fn repository() -> (TestDb, Uuid, Uuid) {
    let (db, workspace_id) = TestDb::new("issues").await;
    let project_id = Uuid::now_v7();
    ProjectService::create_in(
        &db.orm,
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
        &db.orm,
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
            answers: None,
            replies: None,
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

/// File a task through the service, under a key of its own.
async fn file(db: &Db, workspace: Uuid, project: Option<Uuid>, number: i64, title: &str) -> Uuid {
    IssueService::new(db)
        .create(IssueRecord {
            workspace_id: workspace,
            project_id: project,
            repo_id: None,
            milestone_id: None,
            number,
            issue_key: &format!("NEW-{number}"),
            title,
            body: "what to do",
            priority: "medium",
            due_date: None,
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn a_filed_task_starts_in_the_backlog_and_is_found_by_its_key() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = file(&db, workspace, None, 1, "First").await;

    let filed = issues.get(id).await.unwrap();
    assert_eq!(
        (filed.status.as_str(), filed.priority.as_str()),
        ("backlog", "medium")
    );
    assert_eq!(
        issues
            .find_by_key(workspace, "NEW-1")
            .await
            .unwrap()
            .map(|i| i.id),
        Some(id)
    );
    assert!(issues
        .find_by_key(workspace, "NEW-9")
        .await
        .unwrap()
        .is_none());
    assert!(issues.key_taken("NEW-1").await.unwrap());
    assert!(!issues.key_taken("NEW-2").await.unwrap());
}

#[tokio::test]
async fn the_list_hides_finished_tasks_unless_asked_and_counts_them() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let open = file(&db, workspace, None, 1, "Open").await;
    let done = file(&db, workspace, None, 2, "Done").await;
    issues
        .set_status(done, "done", None, "2026-12-01T10:00:00+00:00")
        .await
        .unwrap();

    let active: Vec<Uuid> = issues
        .list(workspace, None, None, false, false, None)
        .await
        .unwrap()
        .iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(active, [open]);
    assert_eq!(
        issues
            .list(workspace, None, None, true, false, None)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        issues
            .list(workspace, None, Some("done"), true, false, None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        issues.finished_count(workspace, &[], false).await.unwrap(),
        1
    );
    assert_eq!(
        issues.finished_count(workspace, &[], true).await.unwrap(),
        1,
        "it belongs to no project"
    );
    assert_eq!(
        issues
            .finished_count(workspace, &[Uuid::now_v7()], false)
            .await
            .unwrap(),
        0
    );
    assert_eq!(issues.recent(workspace, 1).await.unwrap().len(), 1);
}

#[tokio::test]
async fn numbers_and_keys_follow_the_project_or_the_workspace() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let project = crate::services::RepoService::new(&db)
        .get(repo)
        .await
        .unwrap()
        .project_id;
    assert_eq!(
        issues
            .highest_number(workspace, Some(project))
            .await
            .unwrap(),
        None
    );

    let in_project = file(&db, workspace, Some(project), 4, "In the project").await;
    let loose = file(&db, workspace, None, 7, "In no project").await;
    assert_eq!(
        issues
            .highest_number(workspace, Some(project))
            .await
            .unwrap(),
        Some(4)
    );
    assert_eq!(
        issues.highest_number(workspace, None).await.unwrap(),
        Some(7)
    );

    issues.rekey_project(project, "ATL").await.unwrap();
    issues.rekey_workspace(workspace, "HOM").await.unwrap();
    assert_eq!(issues.get(in_project).await.unwrap().issue_key, "ATL-4");
    assert_eq!(issues.get(loose).await.unwrap().issue_key, "HOM-7");
}

#[tokio::test]
async fn a_person_edits_a_task_and_moves_it() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let project = crate::services::RepoService::new(&db)
        .get(repo)
        .await
        .unwrap()
        .project_id;
    let id = file(&db, workspace, None, 1, "Draft").await;

    issues
        .set_text(id, TextField::Title, "Final")
        .await
        .unwrap();
    issues
        .set_text(id, TextField::Body, "do this")
        .await
        .unwrap();
    issues
        .set_text(id, TextField::Priority, "urgent")
        .await
        .unwrap();
    issues
        .set_due_date(id, Some("2027-01-31".into()))
        .await
        .unwrap();
    issues
        .set_assignee(id, Some("human"), Some("me".into()))
        .await
        .unwrap();
    issues.set_abandon_reason(id, "superseded").await.unwrap();
    issues.move_to(id, Some(project), Some(repo)).await.unwrap();

    let edited = issues.get(id).await.unwrap();
    assert_eq!(
        (
            edited.title.as_str(),
            edited.body.as_str(),
            edited.priority.as_str()
        ),
        ("Final", "do this", "urgent")
    );
    assert_eq!(edited.due_date.as_deref(), Some("2027-01-31"));
    assert_eq!(edited.assignee_type.as_deref(), Some("human"));
    assert_eq!(
        (edited.project_id, edited.repo_id),
        (Some(project), Some(repo))
    );
    assert_eq!(edited.issue_key, "NEW-1", "moving keeps the key");
    assert_eq!(issues.unfinished_in_repo(repo).await.unwrap(), 1);

    issues.set_due_date(id, None).await.unwrap();
    issues.set_assignee(id, None, None).await.unwrap();
    let tx = db.orm.begin().await.unwrap();
    IssueService::leave_repo_in(&tx, repo).await.unwrap();
    tx.commit().await.unwrap();
    let cleared = issues.get(id).await.unwrap();
    assert_eq!(
        (cleared.due_date, cleared.assignee_type, cleared.repo_id),
        (None, None, None)
    );
}

#[tokio::test]
async fn an_unlink_whose_transaction_is_dropped_leaves_everything_as_it_was() {
    let (db, workspace, repo) = repository().await;
    let id = task(&db, workspace, Some(repo), 1, "todo").await;
    MemoryService::new(&db)
        .create(
            workspace,
            "repository",
            &repo.to_string(),
            "fact",
            "Builds",
            "with just",
        )
        .await
        .unwrap();

    let tx = db.orm.begin().await.unwrap();
    IssueService::leave_repo_in(&tx, repo).await.unwrap();
    MemoryService::forget_repository_in(&tx, repo)
        .await
        .unwrap();
    RepoService::delete_in(&tx, repo).await.unwrap();
    drop(tx);

    assert_eq!(
        IssueService::new(&db).get(id).await.unwrap().repo_id,
        Some(repo)
    );
    let notes: i64 = sqlx::query_scalar(
        "select count(*) from memories where scope = 'repository' and scope_ref = ?",
    )
    .bind(repo.to_string())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(notes, 1);
    assert!(RepoService::new(&db).find(repo).await.unwrap().is_some());
}

#[tokio::test]
async fn a_merge_is_recorded_with_its_revision_when_there_is_one() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let id = file(&db, workspace, None, 1, "Work").await;

    issues
        .set_merged(id, None, "2026-12-01T10:00:00+00:00")
        .await
        .unwrap();
    let closed = issues.get(id).await.unwrap();
    assert!(closed.merged_at.is_some());
    assert_eq!(closed.merge_revision, None);

    issues
        .set_merged(id, Some("abc123"), "2026-12-01T11:00:00+00:00")
        .await
        .unwrap();
    assert_eq!(
        issues.get(id).await.unwrap().merge_revision.as_deref(),
        Some("abc123")
    );

    let tx = db.orm.begin().await.unwrap();
    IssueService::set_repo_in(&tx, id, Some(repo), "2026-12-01T12:00:00+00:00")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    issues.set_pull_request(id, 5, None, None).await.unwrap();
    assert_eq!(
        issues
            .find_by_pull_request(repo, 5)
            .await
            .unwrap()
            .map(|i| i.id),
        Some(id)
    );
    assert!(issues
        .find_by_pull_request(repo, 6)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_status_change_is_added_to_the_tasks_history() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "todo").await;

    issues
        .record_status_change(id, "todo", "in_progress", None)
        .await
        .unwrap();
    issues
        .record_status_change(id, "in_progress", "in_review", None)
        .await
        .unwrap();

    let history: Vec<(String, String, String)> = sqlx::query_as(
        "select kind, from_status, to_status from issue_events where issue_id = ? order by created_at, rowid",
    )
    .bind(id)
    .fetch_all(&db.pool)
    .await
    .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(
        history[1],
        (
            "status".to_string(),
            "in_progress".to_string(),
            "in_review".to_string()
        )
    );
}

#[tokio::test]
async fn a_repository_choice_is_replaced_and_forgotten() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "todo").await;
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Planner','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','running','model-x',?)")
        .bind(run).bind(id).bind(agent).bind(now).execute(&db.pool).await.unwrap();
    assert_eq!(issues.repo_choice(id).await.unwrap(), None);

    for reason in ["first thought", "it holds the API"] {
        let tx = db.orm.begin().await.unwrap();
        IssueService::set_repo_choice_in(
            &tx,
            NewRepoChoice {
                issue_id: id,
                repo_id: repo,
                run_id: run,
                agent_id: agent,
                reason,
                status: "todo",
                at: now,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let (name, reason, _) = issues.repo_choice(id).await.unwrap().unwrap();
    assert_eq!(
        (name.as_deref(), reason.as_str()),
        (Some("Planner"), "it holds the API")
    );
    assert_eq!(
        issues.repo_choice_made_in(id, "todo").await.unwrap(),
        Some((repo, agent))
    );
    assert_eq!(
        issues.repo_choice_made_in(id, "in_progress").await.unwrap(),
        None
    );

    issues.forget_repo_choice(id).await.unwrap();
    assert_eq!(issues.repo_choice(id).await.unwrap(), None);
}

#[tokio::test]
async fn a_person_names_a_task_by_id_or_key_only_in_their_own_workspaces() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "todo").await;
    let member: Uuid =
        sqlx::query_scalar("select user_id from workspace_members where workspace_id = ? limit 1")
            .bind(workspace)
            .fetch_one(&db.pool)
            .await
            .unwrap();

    assert_eq!(
        issues.named_for(member, "tsk-1").await.unwrap(),
        [id],
        "a key in any case"
    );
    assert_eq!(
        issues.named_for(member, &id.to_string()).await.unwrap(),
        [id]
    );
    assert!(issues.named_for(member, "TSK-9").await.unwrap().is_empty());
    assert!(
        issues
            .named_for(Uuid::now_v7(), "TSK-1")
            .await
            .unwrap()
            .is_empty(),
        "not a member"
    );
}

#[tokio::test]
async fn a_workspace_reports_its_moves_and_what_waits_on_a_person() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let blocked = task(&db, workspace, None, 1, "blocked").await;
    let reviewing = task(&db, workspace, None, 2, "in_review").await;
    task(&db, workspace, None, 3, "in_review").await;
    issues
        .record_status_change(blocked, "in_progress", "blocked", None)
        .await
        .unwrap();
    issues
        .set_pull_request(reviewing, 7, Some("https://example.test/pull/7"), None)
        .await
        .unwrap();

    let history = issues.history(blocked).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].to_status.as_deref(), Some("blocked"));
    assert_eq!(
        issues
            .approval(blocked)
            .await
            .unwrap()
            .map(|approval| approval.id),
        None
    );

    let moved = issues
        .moved_since(workspace, "2020-01-01T00:00:00Z", 100)
        .await
        .unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(
        (moved[0].0.as_str(), moved[0].4.as_deref()),
        ("TSK-1", Some("blocked"))
    );
    assert!(issues
        .moved_since(workspace, "2099-01-01T00:00:00Z", 100)
        .await
        .unwrap()
        .is_empty());

    let waiting = issues.waiting_on_a_person(workspace, 100).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].4.is_some(), "when it was blocked");

    let ready = issues.ready_for_review(workspace, 100).await.unwrap();
    assert_eq!(ready.len(), 1, "only the one with a pull request");
    assert_eq!((ready[0].1, ready[0].3), (reviewing, 7));
}

#[tokio::test]
async fn the_top_level_list_leaves_out_sub_tasks() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let parent = file(&db, workspace, None, 1, "Parent").await;
    let child = file(&db, workspace, None, 2, "Child").await;
    let loose = file(&db, workspace, None, 3, "Loose").await;
    IssueLinkService::new(&db)
        .place_under(child, parent, &now_rfc3339())
        .await
        .unwrap();
    let ids = |top: bool| {
        let issues = &issues;
        async move {
            let mut ids: Vec<Uuid> = issues
                .list(workspace, None, None, false, top, None)
                .await
                .unwrap()
                .iter()
                .map(|i| i.id)
                .collect();
            ids.sort();
            ids
        }
    };
    let mut top = vec![parent, loose];
    top.sort();
    assert_eq!(ids(true).await, top);
    assert_eq!(ids(false).await.len(), 3);
}

#[tokio::test]
async fn open_counts_group_open_tasks_by_project_and_status() {
    let (db, workspace, _) = repository().await;
    let project: Uuid = sqlx::query_scalar("select id from projects")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    for (number, status) in [(1, "todo"), (2, "todo"), (3, "done"), (4, "blocked")] {
        task(&db, workspace, None, number, status).await;
    }
    sqlx::query("update issues set project_id = ? where number in (1, 2, 3)")
        .bind(project)
        .execute(&db.pool)
        .await
        .unwrap();

    let mut counts = IssueService::new(&db).open_counts(workspace).await.unwrap();
    counts.sort();
    assert_eq!(
        counts,
        vec![
            (None, "blocked".to_string(), 1),
            (Some(project), "todo".to_string(), 2)
        ],
        "a finished task is not counted"
    );
}
