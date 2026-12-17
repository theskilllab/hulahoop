use crate::db::Db;
use crate::engine::Engine;
use crate::lumi::named_tasks::task_keys;
use crate::services::comments::NewComment;
use crate::services::issues::IssueRecord;
use crate::services::testing::TestDb;
use crate::services::{CommentService, IssueService, WorkspaceService};
use uuid::Uuid;

/// A workspace with Lumi set up, a repository for its jobs, and three tasks.
pub(super) async fn workspace() -> (TestDb, Engine, Uuid) {
    let (db, workspace) = TestDb::new("lumi-named").await;
    let now = "2026-12-01T09:00:00+00:00";
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'App',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'app','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("update workspaces set lumi_harness = 'pi', lumi_model = 'opencode-go/model-x' where id = ?")
        .bind(workspace).execute(&db.pool).await.unwrap();
    for (number, title, body) in [
        (93, "Agents page", "The agent list has the wrong padding."),
        (94, "Login screen", "The sign-in button is off centre."),
        (95, "Empty", ""),
    ] {
        IssueService::new(&db)
            .create(IssueRecord {
                workspace_id: workspace,
                project_id: None,
                repo_id: None,
                milestone_id: None,
                number,
                issue_key: &format!("HUL-{number}"),
                title,
                body,
                priority: "medium",
                due_date: None,
            })
            .await
            .unwrap();
    }
    let engine = Engine::new(Db {
        pool: db.pool.clone(),
        orm: db.orm.clone(),
        data_dir: db.data_dir.clone(),
        changes: db.changes.clone(),
    });
    (db, engine, workspace)
}

/// What the newest Lumi job was sent as its message.
pub(super) async fn sent(db: &TestDb) -> String {
    sqlx::query_scalar("select json_extract(payload, '$.message') from runner_jobs where kind = 'lumi' order by created_at desc limit 1")
        .fetch_one(&db.pool)
        .await
        .unwrap()
}

#[test]
fn a_key_is_letters_a_dash_and_a_number() {
    assert_eq!(
        task_keys("compare hul-93 with HUL-94, then HUL-94 again"),
        ["HUL-93", "HUL-94"]
    );
    assert_eq!(task_keys("Task HUL-94 — UI Issues on Login"), ["HUL-94"]);
    assert_eq!(task_keys("(BAL2-7)."), ["BAL2-7"]);
    assert!(task_keys("x-1, 9A-2, HUL-, HUL-9a, -12, well-known, 2026-12-03").is_empty());
}

#[tokio::test]
async fn the_task_the_panel_is_open_on_is_sent_in_full() {
    let (db, engine, workspace) = workspace().await;

    engine
        .ask_lumi(
            workspace,
            "does this make sense?",
            Some("Task HUL-94 — Login screen"),
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();

    let message = sent(&db).await;
    assert!(
        message.contains("## Task HUL-94: Login screen"),
        "{message}"
    );
    assert!(message.contains("The sign-in button is off centre."));
    assert!(
        !message.contains("wrong padding"),
        "only the task that was open"
    );
    assert!(message.ends_with("Looking at: Task HUL-94 — Login screen\n\ndoes this make sense?"));
}

#[tokio::test]
async fn tasks_named_in_the_question_are_sent_in_full_once_each() {
    let (db, engine, workspace) = workspace().await;

    engine
        .ask_lumi(
            workspace,
            "how do hul-93 and HUL-94 differ? and HUL-93 vs HUL-999?",
            Some("agents"),
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();

    let message = sent(&db).await;
    assert_eq!(message.matches("## Task HUL-93:").count(), 1);
    assert_eq!(message.matches("## Task HUL-94:").count(), 1);
    assert!(message.contains("wrong padding") && message.contains("off centre"));
    assert!(
        !message.contains("HUL-999:"),
        "a key no task has is skipped"
    );
}

#[tokio::test]
async fn a_question_that_names_no_task_is_sent_as_it_was() {
    let (db, engine, workspace) = workspace().await;

    engine
        .ask_lumi(
            workspace,
            "what should I work on next?",
            Some("tasks"),
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(
        sent(&db).await,
        "Looking at: tasks\n\nwhat should I work on next?"
    );
}

#[tokio::test]
async fn a_mention_on_a_task_does_not_send_that_task_twice() {
    let (db, engine, workspace) = workspace().await;
    let issue = IssueService::new(&db)
        .find_by_key(workspace, "HUL-94")
        .await
        .unwrap()
        .unwrap();
    CommentService::new(&db)
        .add(NewComment {
            issue_id: issue.id,
            author_type: "human",
            author_id: None,
            body: "Is this the same as HUL-93?",
            pinned: false,
            run_id: None,
            answers: None,
            replies: None,
        })
        .await
        .unwrap();

    engine
        .ask_lumi_about(
            workspace,
            "is HUL-94 the same as HUL-93?",
            Some("Task HUL-94"),
            Some(issue.id),
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();

    let message = sent(&db).await;
    assert!(message.starts_with("## Task HUL-94: Login screen"));
    assert_eq!(message.matches("## Task HUL-94:").count(), 1);
    assert_eq!(message.matches("## Task HUL-93:").count(), 1);
}

#[tokio::test]
async fn a_task_of_another_workspace_is_never_sent() {
    let (db, engine, workspace) = workspace().await;
    let other = WorkspaceService::new(&db)
        .create("Other", "SEC")
        .await
        .unwrap()
        .id;
    IssueService::new(&db)
        .create(IssueRecord {
            workspace_id: other,
            project_id: None,
            repo_id: None,
            milestone_id: None,
            number: 1,
            issue_key: "SEC-1",
            title: "Theirs",
            body: "Not for this workspace.",
            priority: "medium",
            due_date: None,
        })
        .await
        .unwrap();

    engine
        .ask_lumi(
            workspace,
            "what does SEC-1 say?",
            None,
            engine.db.local_user_id().await.unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(sent(&db).await, "what does SEC-1 say?");
}
