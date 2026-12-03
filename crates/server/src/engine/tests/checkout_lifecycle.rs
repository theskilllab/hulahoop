use super::Engine;
use crate::db::Db;
use crate::services::IssueService;
use crate::services::RunnerJobService;
use chrono::Utc;
use hulahoop_core::contract;
use hulahoop_core::IssueEvent;
use std::env;
use uuid::Uuid;

/// A task in review on a repository with one published head, ready to merge.
async fn task_in_review(name: &str) -> (Engine, Uuid, Uuid, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-{name}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent, issue, run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Keep',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?, 'KEP-1',1,'Task','in_review',?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_revision, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x','0123456789abcdef0123456789abcdef01234567',?)")
            .bind(run).bind(issue).bind(repo).bind(agent).bind(now).execute(&db.pool).await.unwrap();
    (Engine::new(db), project, repo, issue)
}

async fn jobs(engine: &Engine, kind: &str) -> Vec<(Option<Uuid>, Option<Uuid>, String)> {
    sqlx::query_as(
        "select repo_id, issue_id, payload from runner_jobs where kind = ? order by created_at",
    )
    .bind(kind)
    .fetch_all(&engine.db.pool)
    .await
    .unwrap()
}

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

async fn base_revision(engine: &Engine, repo: Uuid) -> Option<String> {
    sqlx::query_scalar("select base_revision from repos where id = ?")
        .bind(repo)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap()
}

/// Claims queued jobs until one of `kind` comes up.
async fn claim(engine: &Engine, kind: &str) -> Uuid {
    loop {
        let job = RunnerJobService::new(&engine.db)
            .claim(false)
            .await
            .unwrap()
            .expect(kind);
        if job.kind == kind {
            return job.id;
        }
    }
}

/// An open pull request follows the work: a newer published head is pushed
/// to it, one push at a time, and a head already pushed is not pushed again.
#[tokio::test]
async fn a_rework_pushes_its_head_to_the_open_pull_request() {
    let (engine, _project, repo, issue) = task_in_review("pr-follows").await;
    let first: Uuid = sqlx::query_scalar("select id from runs where issue_id = ?")
        .bind(issue)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    sqlx::query("update runs set head_bookmark = 'issue/x/head/1' where id = ?")
        .bind(first)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    sqlx::query("update issues set pr_number = 7, pr_branch = 'b' where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let pushed = RunnerJobService::new(&engine.db)
        .queue(
            repo,
            Some(issue),
            "open_pr",
            serde_json::json!({ "run_id": first }),
        )
        .await
        .unwrap();
    sqlx::query("update runner_jobs set status = 'succeeded' where id = ?")
        .bind(pushed)
        .execute(&engine.db.pool)
        .await
        .unwrap();

    // The head already on the pull request is not pushed again.
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    engine.ensure_pull_request(&task).await.unwrap();
    assert_eq!(jobs(&engine, "open_pr").await.len(), 1);

    // A rework publishes a newer head: it goes to the same pull request.
    let second = Uuid::now_v7();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_bookmark, head_revision, created_at) select ?, issue_id, repo_id, agent_id, 2, 'main', 'prompt', '/tmp', 'succeeded', 'model-x', 'issue/x/head/2', 'fedcba', ? from runs where id = ?")
            .bind(second)
            .bind(Utc::now() + chrono::Duration::minutes(1))
            .bind(first)
            .execute(&engine.db.pool)
            .await
            .unwrap();
    engine.ensure_pull_request(&task).await.unwrap();
    let queued = jobs(&engine, "open_pr").await;
    assert_eq!(queued.len(), 2);
    let payload: serde_json::Value = serde_json::from_str(&queued[1].2).unwrap();
    assert_eq!(
        payload["run_id"].as_str(),
        Some(second.to_string().as_str())
    );

    // While that push is pending, asking again queues nothing more.
    engine.ensure_pull_request(&task).await.unwrap();
    assert_eq!(jobs(&engine, "open_pr").await.len(), 2);
}

/// A person moving a task into In review gets the pull request an agent's
/// handover would have opened (HUL-5 sat in In review without one).
#[tokio::test]
async fn a_person_moving_a_task_into_review_opens_its_pull_request() {
    let (engine, _project, _repo, issue) = task_in_review("pr-on-move").await;
    sqlx::query("update runs set head_bookmark = 'issue/x/head/1' where issue_id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    engine
        .move_to(issue, hulahoop_core::IssueStatus::Blocked)
        .await
        .unwrap();
    assert!(jobs(&engine, "open_pr").await.is_empty());
    engine
        .move_to(issue, hulahoop_core::IssueStatus::InReview)
        .await
        .unwrap();
    assert_eq!(jobs(&engine, "open_pr").await.len(), 1);
}

/// A block remembers where the task was, whoever moved it there, so an
/// answer sends it back. An answer that cannot move the task leaves no
/// comment behind.
#[tokio::test]
async fn an_answer_returns_a_blocked_task_to_where_it_was() {
    let (engine, _project, _repo, issue) = task_in_review("answer-block").await;
    let comments = |engine: &Engine| {
        let pool = engine.db.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>("select count(*) from comments where issue_id = ?")
                .bind(issue)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };

    let blocked = engine
        .move_to(issue, hulahoop_core::IssueStatus::Blocked)
        .await
        .unwrap();
    assert_eq!(blocked.status_before_blocked.as_deref(), Some("in_review"));
    let answered = engine.resume_issue(issue, "looked at it").await.unwrap();
    assert_eq!(answered.status, "in_review");

    // A block from before the task remembered: refused, and nothing written.
    sqlx::query("update issues set status = 'blocked', status_before_blocked = null where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let before = comments(&engine).await;
    assert!(engine.resume_issue(issue, "again").await.is_err());
    assert_eq!(comments(&engine).await, before);
}

/// A merge without a pull request lands the head on the remote's base
/// branch through a runner, and deletes the task's checkout, which no turn
/// will use again. The base only moves once the landing succeeded.
#[tokio::test]
async fn a_merge_without_a_pull_request_lands_and_cleans_up() {
    let (engine, project, repo, issue) = task_in_review("merge-cleanup").await;
    let merged = engine.merge_issue(issue).await.unwrap();
    assert_eq!(merged.status, "done");

    assert!(jobs(&engine, "fetch").await.is_empty());
    let lands = jobs(&engine, "land").await;
    assert_eq!(lands.len(), 1);
    assert_eq!((lands[0].0, lands[0].1), (Some(repo), Some(issue)));
    let payload: serde_json::Value = serde_json::from_str(&lands[0].2).unwrap();
    assert_eq!(payload["revision"].as_str(), Some(HEAD));
    assert_eq!(base_revision(&engine, repo).await, None);

    let land = claim(&engine, "land").await;
    engine
        .complete_job(land, serde_json::json!({ "base_revision": HEAD }), None)
        .await
        .unwrap();
    assert_eq!(base_revision(&engine, repo).await.as_deref(), Some(HEAD));

    let cleanups = jobs(&engine, "cleanup").await;
    assert_eq!(cleanups.len(), 1);
    let (cleanup_repo, cleanup_issue, payload) = &cleanups[0];
    assert_eq!((*cleanup_repo, *cleanup_issue), (Some(repo), Some(issue)));
    let payload: serde_json::Value = serde_json::from_str(payload).unwrap();
    let expected = contract::checkout_dir(&engine.db.data_dir, &project.to_string(), &issue);
    assert_eq!(payload["checkout"].as_str(), expected.to_str());
}

/// A landing that fails leaves the base alone and says why on the task.
#[tokio::test]
async fn a_failed_landing_is_reported_on_the_task() {
    let (engine, _, repo, issue) = task_in_review("land-failed").await;
    engine.merge_issue(issue).await.unwrap();
    let land = claim(&engine, "land").await;
    engine
        .complete_job(
            land,
            serde_json::json!({}),
            Some("main could not move forward".into()),
        )
        .await
        .unwrap();
    assert_eq!(base_revision(&engine, repo).await, None);
    let bodies: Vec<String> =
        sqlx::query_scalar("select body from comments where issue_id = ? order by created_at")
            .bind(issue)
            .fetch_all(&engine.db.pool)
            .await
            .unwrap();
    assert!(
        bodies
            .iter()
            .any(|body| body.contains("main could not move forward")),
        "{bodies:?}"
    );
}

/// A fetch never moves the base back: neither when the remote is behind the
/// base it was compared with, nor when the base changed (a landing) while
/// the fetch was out.
#[tokio::test]
async fn a_fetch_never_replaces_a_newer_base() {
    let (engine, _, repo, _) = task_in_review("fetch-newer").await;
    let fetch = RunnerJobService::new(&engine.db)
        .queue(repo, None, "fetch", serde_json::json!({}))
        .await
        .unwrap();
    assert_eq!(claim(&engine, "fetch").await, fetch);
    sqlx::query("update repos set base_revision = ? where id = ?")
        .bind(HEAD)
        .bind(repo)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    engine
        .complete_job(
            fetch,
            serde_json::json!({ "base_revision": "older", "behind": false, "compared_with": "" }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(base_revision(&engine, repo).await.as_deref(), Some(HEAD));

    let behind = RunnerJobService::new(&engine.db)
        .queue(repo, None, "fetch", serde_json::json!({}))
        .await
        .unwrap();
    claim(&engine, "fetch").await;
    engine
        .complete_job(
            behind,
            serde_json::json!({ "base_revision": "older", "behind": true, "compared_with": HEAD }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(base_revision(&engine, repo).await.as_deref(), Some(HEAD));

    let ahead = RunnerJobService::new(&engine.db)
        .queue(repo, None, "fetch", serde_json::json!({}))
        .await
        .unwrap();
    claim(&engine, "fetch").await;
    engine
        .complete_job(
            ahead,
            serde_json::json!({ "base_revision": "newer", "behind": false, "compared_with": HEAD }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(base_revision(&engine, repo).await.as_deref(), Some("newer"));
}

/// Reopening a finished task keeps its checkout: the cleanup still queued
/// for it is dropped before a runner deletes what the next turn needs.
#[tokio::test]
async fn reopening_a_task_drops_its_queued_cleanup() {
    let (engine, _, _, issue) = task_in_review("reopen-cleanup").await;
    engine.transition(issue, IssueEvent::Abandon).await.unwrap();
    assert_eq!(jobs(&engine, "cleanup").await.len(), 1);
    engine.transition(issue, IssueEvent::Reopen).await.unwrap();
    assert!(jobs(&engine, "cleanup").await.is_empty());
}

/// A cancelled task loses its checkout too, but only once no run of it is
/// live: a turn never has its checkout deleted under it.
#[tokio::test]
async fn a_cancelled_task_is_cleaned_up_after_its_last_run() {
    let (engine, _, _, issue) = task_in_review("cancel-cleanup").await;
    sqlx::query("update runs set status = 'running' where issue_id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let cancelled = engine.transition(issue, IssueEvent::Abandon).await.unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert_eq!(jobs(&engine, "cleanup").await.len(), 1);
    assert!(RunnerJobService::new(&engine.db)
        .claim(false)
        .await
        .unwrap()
        .is_none());

    sqlx::query("update runs set status = 'cancelled' where issue_id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let claimed = RunnerJobService::new(&engine.db)
        .claim(false)
        .await
        .unwrap()
        .expect("cleanup");
    assert_eq!(claimed.kind, "cleanup");
    // Moving a finished task again queues nothing more.
    assert!(engine.transition(issue, IssueEvent::Abandon).await.is_err());
    assert_eq!(jobs(&engine, "cleanup").await.len(), 1);
}

const WORKFLOWS_REFUSAL: &str = "git could not push hulahoop/KEP-1: To github.com:acme/repo.git\n \
        ! [remote rejected] hulahoop/KEP-1 -> hulahoop/KEP-1 (refusing to allow a GitHub App to \
        create or update workflow `.github/workflows/ci.yml` without `workflows` permission)\n\
        error: failed to push some refs";

/// Queues a job of `kind` for the task and marks it running, as a runner
/// that claimed it would.
async fn running_job(engine: &Engine, repo: Uuid, issue: Uuid, kind: &str) -> Uuid {
    let job = RunnerJobService::new(&engine.db)
        .queue(repo, Some(issue), kind, serde_json::json!({}))
        .await
        .unwrap();
    sqlx::query("update runner_jobs set status = 'running' where id = ?")
        .bind(job)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    job
}

async fn server_comments(engine: &Engine, issue: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "select body from comments where issue_id = ? and author_type = 'server' order by rowid",
    )
    .bind(issue)
    .fetch_all(&engine.db.pool)
    .await
    .unwrap()
}

/// HUL-43: GitHub refused the push because the app lacks `workflows`. The
/// task says so, naming the permission, instead of staying silent.
#[tokio::test]
async fn a_push_refused_for_workflows_names_the_permission_on_the_task() {
    let (engine, _, repo, issue) = task_in_review("open-pr-workflows").await;
    let job = running_job(&engine, repo, issue, "open_pr").await;
    engine
        .complete_job(job, serde_json::json!({}), Some(WORKFLOWS_REFUSAL.into()))
        .await
        .unwrap();
    let bodies = server_comments(&engine, issue).await;
    let comment = bodies
        .iter()
        .find(|b| b.contains("could not be opened"))
        .unwrap_or_else(|| panic!("no failure comment: {bodies:?}"));
    assert!(comment.contains("`workflows`"), "{comment}");
    assert!(comment.contains("Workflows"), "{comment}");
    assert!(comment.contains("write"), "{comment}");
    assert!(
        comment.contains("pushing a branch that changes a file under .github/workflows"),
        "{comment}"
    );
    assert!(comment.contains("GitHub said: "), "{comment}");
    assert!(comment.contains(WORKFLOWS_REFUSAL), "{comment}");
}

/// Any other failure to open the pull request is also said on the task,
/// with the runner's reason.
#[tokio::test]
async fn a_failed_pull_request_job_says_why_on_the_task() {
    let (engine, _, repo, issue) = task_in_review("open-pr-failed").await;
    let job = running_job(&engine, repo, issue, "open_pr").await;
    let error = "the remote hung up unexpectedly";
    engine
        .complete_job(job, serde_json::json!({}), Some(error.into()))
        .await
        .unwrap();
    let bodies = server_comments(&engine, issue).await;
    assert!(
        bodies
            .iter()
            .any(|b| b == &format!("The pull request could not be opened: {error}")),
        "{bodies:?}"
    );
}

/// A landing refused for `workflows` keeps its usual comment and names
/// the permission after it.
#[tokio::test]
async fn a_landing_refused_for_workflows_names_the_permission() {
    let (engine, _, repo, issue) = task_in_review("land-workflows").await;
    engine.merge_issue(issue).await.unwrap();
    let land = claim(&engine, "land").await;
    let error = "pushing main to the repository's remote failed: ! [remote rejected] main -> main \
            (refusing to allow a GitHub App to create or update workflow `.github/workflows/ci.yml` \
            without `workflows` permission)";
    engine
        .complete_job(land, serde_json::json!({}), Some(error.into()))
        .await
        .unwrap();
    assert_eq!(base_revision(&engine, repo).await, None);
    let bodies = server_comments(&engine, issue).await;
    let comment = bodies
        .iter()
        .find(|b| b.starts_with("The merge could not be pushed to the repository: "))
        .unwrap_or_else(|| panic!("no landing comment: {bodies:?}"));
    assert!(
        comment.contains(
            "The base branch there is unchanged; land the work by hand or rework the task. "
        ),
        "the existing wording should come first: {comment}"
    );
    assert!(comment.contains("`workflows`"), "{comment}");
}

/// A review that GitHub refused for lack of `pull_requests` says so.
#[tokio::test]
async fn a_refused_review_names_the_permission_on_the_task() {
    let (engine, _, repo, issue) = task_in_review("review-refused").await;
    let job = running_job(&engine, repo, issue, "review_pr").await;
    let error = "github refused the review (403 Forbidden): Resource not accessible by integration";
    engine
        .complete_job(job, serde_json::json!({}), Some(error.into()))
        .await
        .unwrap();
    let bodies = server_comments(&engine, issue).await;
    let comment = bodies
        .iter()
        .find(|b| b.starts_with("The review could not be posted: "))
        .unwrap_or_else(|| panic!("no review comment: {bodies:?}"));
    assert!(comment.contains("`pull_requests`"), "{comment}");
    assert!(
        comment.contains(&format!("GitHub said: {error}")),
        "{comment}"
    );
}

/// Check runs GitHub refused for lack of `checks` are said on the task, but
/// an ordinary check-watch failure (a timeout) adds no comment.
#[tokio::test]
async fn a_failed_check_watch_without_a_permission_problem_stays_quiet() {
    let (engine, _, repo, issue) = task_in_review("watch-quiet").await;
    let before = server_comments(&engine, issue).await;
    let job = running_job(&engine, repo, issue, "watch_checks").await;
    engine
        .complete_job(
            job,
            serde_json::json!({}),
            Some("the checks did not finish within 60 minutes".into()),
        )
        .await
        .unwrap();
    assert_eq!(server_comments(&engine, issue).await, before);

    let job = running_job(&engine, repo, issue, "watch_checks").await;
    engine
            .complete_job(
                job,
                serde_json::json!({}),
                Some(
                    "github refused the check runs (403 Forbidden): Resource not accessible by integration"
                        .into(),
                ),
            )
            .await
            .unwrap();
    let after = server_comments(&engine, issue).await;
    assert!(
        after
            .iter()
            .any(|b| b.starts_with("The checks could not be read: ") && b.contains("`checks`")),
        "{after:?}"
    );
}
