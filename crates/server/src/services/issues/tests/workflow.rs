//! The workflow's writes that no other test reaches: the run a task points
//! at, the branch another task holds, the pull request's text, the line a
//! task leaves in Backlog, the repair of missed merges and Lumi's question.

use super::*;
use sea_orm::TransactionTrait;
use sqlx::AssertSqlSafe;

/// A text column of a task, read as stored.
async fn column(db: &Db, id: Uuid, name: &str) -> Option<String> {
    sqlx::query_scalar(AssertSqlSafe(format!(
        "select {name} from issues where id = ?"
    )))
    .bind(id)
    .fetch_one(&db.pool)
    .await
    .unwrap()
}

/// The run a task points at as the work under review.
async fn current_run(db: &Db, id: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("select current_run_id from issues where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

/// A run on `issue` in `status`, created at `at`, with a published head when
/// `head` is given.
async fn run(
    db: &Db,
    workspace: Uuid,
    issue: Uuid,
    status: &str,
    at: &str,
    head: Option<&str>,
) -> Uuid {
    let (agent, id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(format!("Agent {id}")).bind(at).bind(at)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_bookmark, created_at) values (?,?,null,?,1,'main','prompt','/tmp',?,'model-x',?,?)")
        .bind(id).bind(issue).bind(agent).bind(status).bind(head).bind(at)
        .execute(&db.pool).await.unwrap();
    id
}

#[tokio::test]
async fn a_task_points_at_its_newest_succeeded_run_published_or_not() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "in_review").await;

    issues.point_at_newest_run(id, false).await.unwrap();
    assert_eq!(current_run(&db, id).await, None, "no succeeded run yet");

    let older = run(
        &db,
        workspace,
        id,
        "succeeded",
        "2026-12-01T10:00:00+00:00",
        Some("issue-1"),
    )
    .await;
    let newer = run(
        &db,
        workspace,
        id,
        "succeeded",
        "2026-12-01T11:00:00+00:00",
        None,
    )
    .await;
    run(
        &db,
        workspace,
        id,
        "failed",
        "2026-12-01T12:00:00+00:00",
        Some("issue-1"),
    )
    .await;

    issues.point_at_newest_run(id, true).await.unwrap();
    assert_eq!(
        current_run(&db, id).await,
        Some(older),
        "only a published run counts"
    );
    issues.point_at_newest_run(id, false).await.unwrap();
    assert_eq!(
        current_run(&db, id).await,
        Some(newer),
        "the newest succeeded run"
    );

    let other = task(&db, workspace, None, 2, "in_review").await;
    issues.set_current_run(other, newer).await.unwrap();
    issues.point_at_newest_run(other, false).await.unwrap();
    assert_eq!(
        current_run(&db, other).await,
        None,
        "another task's runs never count"
    );
}

#[tokio::test]
async fn a_branch_is_held_by_its_pull_request_or_by_a_name_not_yet_opened() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let asking = task(&db, workspace, Some(repo), 1, "in_progress").await;
    let opened = task(&db, workspace, Some(repo), 2, "in_review").await;
    let named = task(&db, workspace, Some(repo), 3, "in_progress").await;
    issues
        .set_pull_request(
            opened,
            7,
            Some("https://github.com/example/thing/pull/7"),
            Some("feat/opened"),
        )
        .await
        .unwrap();
    issues.set_branch_name(named, "feat/named").await.unwrap();

    assert_eq!(
        issues
            .branch_holder(repo, "feat/opened", asking)
            .await
            .unwrap()
            .as_deref(),
        Some("TSK-2")
    );
    assert_eq!(
        issues
            .branch_holder(repo, "feat/named", asking)
            .await
            .unwrap()
            .as_deref(),
        Some("TSK-3")
    );
    assert_eq!(
        issues
            .branch_holder(repo, "feat/opened", opened)
            .await
            .unwrap(),
        None,
        "never the task that asks"
    );

    issues
        .set_pull_request(named, 8, None, Some("feat/elsewhere"))
        .await
        .unwrap();
    assert_eq!(
        issues
            .branch_holder(repo, "feat/named", asking)
            .await
            .unwrap(),
        None,
        "a name counts only while no pull request is open"
    );

    let project_id = sqlx::query_scalar("select project_id from repos where id = ?")
        .bind(repo)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let other_repo = RepoService::create_in(
        &db.orm,
        NewRepo {
            project_id,
            name: "other",
            remote_url: "https://github.com/example/other",
            vcs: "jj",
            base_bookmark: "main",
        },
    )
    .await
    .unwrap();
    assert_eq!(
        issues
            .branch_holder(other_repo, "feat/opened", asking)
            .await
            .unwrap(),
        None,
        "never a task of another repository"
    );
}

#[tokio::test]
async fn a_pull_request_text_left_out_keeps_what_is_stored() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, Some(repo), 1, "in_progress").await;

    issues
        .set_pull_request_text(id, Some("Title"), Some("Body"))
        .await
        .unwrap();
    issues
        .set_pull_request_text(id, None, Some("New body"))
        .await
        .unwrap();
    assert_eq!(column(&db, id, "pr_title").await.as_deref(), Some("Title"));
    assert_eq!(
        column(&db, id, "pr_description").await.as_deref(),
        Some("New body")
    );

    issues
        .set_pull_request_text(id, Some("New title"), None)
        .await
        .unwrap();
    issues.set_pull_request_text(id, None, None).await.unwrap();
    assert_eq!(
        column(&db, id, "pr_title").await.as_deref(),
        Some("New title")
    );
    assert_eq!(
        column(&db, id, "pr_description").await.as_deref(),
        Some("New body")
    );
}

#[tokio::test]
async fn only_backlog_takes_a_task_out_of_the_line() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "in_progress").await;
    let place = "2026-12-01T09:30:00+00:00";
    sqlx::query("update issues set line_entered_at = ? where id = ?")
        .bind(place)
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();

    for status in ["in_review", "blocked", "todo", "in_progress"] {
        issues
            .set_status(id, status, None, "2026-12-01T10:00:00+00:00")
            .await
            .unwrap();
        assert_eq!(
            column(&db, id, "line_entered_at").await.as_deref(),
            Some(place),
            "{status} keeps the place"
        );
    }
    issues
        .set_status(id, "backlog", None, "2026-12-01T11:00:00+00:00")
        .await
        .unwrap();
    assert_eq!(column(&db, id, "line_entered_at").await, None);
    assert_eq!(column(&db, id, "status").await.as_deref(), Some("backlog"));
    assert_eq!(
        column(&db, id, "updated_at").await.as_deref(),
        Some("2026-12-01T11:00:00+00:00"),
        "the caller's time"
    );
}

#[tokio::test]
async fn a_missed_merge_is_recorded_once_and_a_checked_task_leaves_the_repair() {
    let (db, workspace, repo) = repository().await;
    let issues = IssueService::new(&db);
    let missed = task(&db, workspace, Some(repo), 1, "done").await;
    let checked = task(&db, workspace, Some(repo), 2, "done").await;
    for (id, number) in [(missed, 1), (checked, 2)] {
        issues
            .set_pull_request(id, number, None, None)
            .await
            .unwrap();
    }
    let updated = column(&db, missed, "updated_at").await;

    let keys: Vec<String> = issues
        .missed_merges()
        .await
        .unwrap()
        .into_iter()
        .map(|merge| merge.issue_key)
        .collect();
    assert_eq!(keys, ["TSK-1", "TSK-2"], "oldest first");

    issues.mark_merge_checked(checked).await.unwrap();
    issues
        .record_missed_merge(missed, "feedface", "2026-12-01T10:00:00Z")
        .await
        .unwrap();
    issues
        .record_missed_merge(missed, "cafebabe", "2026-12-02T10:00:00Z")
        .await
        .unwrap();

    assert_eq!(
        column(&db, missed, "merge_revision").await.as_deref(),
        Some("feedface")
    );
    assert_eq!(
        column(&db, missed, "merged_at").await.as_deref(),
        Some("2026-12-01T10:00:00Z"),
        "a merge already recorded stays"
    );
    assert!(column(&db, missed, "merge_checked_at").await.is_some());
    assert_eq!(
        column(&db, missed, "updated_at").await,
        updated,
        "an old task keeps its place"
    );
    assert!(column(&db, checked, "merge_checked_at").await.is_some());
    assert!(issues.missed_merges().await.unwrap().is_empty());
}

#[tokio::test]
async fn lumi_s_question_is_released_once_and_never_restored_over_a_newer_one() {
    let (db, workspace, _) = repository().await;
    let issues = IssueService::new(&db);
    let id = task(&db, workspace, None, 1, "in_progress").await;
    let (first, second) = (question(&db, id).await, question(&db, id).await);
    let tx = db.orm.begin().await.unwrap();
    assert!(IssueService::claim_lumi_question_in(&tx, id, first)
        .await
        .unwrap());
    tx.commit().await.unwrap();

    assert!(
        !issues.release_lumi_question(id, second).await.unwrap(),
        "not that question"
    );
    assert!(issues.release_lumi_question(id, first).await.unwrap());
    assert!(
        !issues.release_lumi_question(id, first).await.unwrap(),
        "already closed"
    );
    assert_eq!(current_question(&db, id).await, None);

    issues.restore_lumi_question(id, first).await.unwrap();
    assert_eq!(current_question(&db, id).await, Some(first), "reopened");

    issues.release_lumi_question(id, first).await.unwrap();
    let tx = db.orm.begin().await.unwrap();
    IssueService::claim_lumi_question_in(&tx, id, second)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    issues.restore_lumi_question(id, first).await.unwrap();
    assert_eq!(
        current_question(&db, id).await,
        Some(second),
        "the newer question stays"
    );
}

/// Lumi's open question on a task.
async fn current_question(db: &Db, id: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("select lumi_question_id from issues where id = ?")
        .bind(id)
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

/// A question Lumi asks on a task, stored as a comment.
async fn question(db: &Db, issue_id: Uuid) -> Uuid {
    CommentService::new(db)
        .add(NewComment {
            issue_id,
            author_type: "lumi",
            author_id: None,
            body: "Which database?",
            pinned: false,
            run_id: None,
            answers: None,
            replies: None,
        })
        .await
        .unwrap()
}
