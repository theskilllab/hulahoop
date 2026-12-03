use super::Engine;
use crate::db::Db;
use crate::services::IssueService;
use crate::services::RunnerJobService;
use chrono::{Duration, Utc};
use std::{env, fs};
use uuid::Uuid;

/// When the runner reports the pull request it opened, the task gets an
/// agent comment naming it, carrying the run's summary, linked to the run.
#[tokio::test]
async fn an_opened_pull_request_is_announced_on_the_run() {
    let directory = env::temp_dir().join(format!("hulahoop-pr-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent, issue, run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'PR',?)")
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
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?, 'PR-1',1,'Task','in_review',?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, summary, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x','Added the button.',?)")
            .bind(run).bind(issue).bind(repo).bind(agent).bind(now).execute(&db.pool).await.unwrap();

    let engine = Engine::new(db);
    let job = RunnerJobService::new(&engine.db)
        .queue(
            repo,
            Some(issue),
            "open_pr",
            serde_json::json!({ "run_id": run.to_string() }),
        )
        .await
        .unwrap();
    sqlx::query("update runner_jobs set status = 'running' where id = ?")
        .bind(job)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    engine
        .complete_job(
            job,
            serde_json::json!({
                "pr_number": 7,
                "pr_url": "https://github.com/acme/repo/pull/7",
                "pr_branch": "issue/7",
                "run_id": run.to_string(),
            }),
            None,
        )
        .await
        .unwrap();

    let (body, author, linked): (String, String, Option<Uuid>) = sqlx::query_as(
            "select body, author_type, run_id from comments where issue_id = ? and body like 'Opened pull request%'",
        )
        .bind(issue)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(body.starts_with("Opened pull request #7: https://github.com/acme/repo/pull/7"));
    assert!(body.contains("Added the button."), "{body}");
    assert_eq!(author, "agent");
    assert_eq!(linked, Some(run));
    assert_eq!(
        IssueService::new(&engine.db)
            .get(issue)
            .await
            .unwrap()
            .pr_number,
        Some(7)
    );

    let _ = fs::remove_dir_all(directory);
}

/// The summary an agent closes its turn with is posted as its comment and
/// carries the run it came from, so the thread links back to the run.
#[tokio::test]
async fn a_summary_comment_carries_its_run() {
    let directory = env::temp_dir().join(format!("hulahoop-summary-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent, issue, run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Sum',?)")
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
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?, 'SUM-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("summary-artifacts");
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at) values (?,?,?,?,1,'main','prompt',?,'running','model-x',?,?)")
            .bind(run).bind(issue).bind(repo).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();

    let engine = Engine::new(db);
    let completion: super::RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": "Added the button.",
        "changed_paths": ["src/button.rs"],
        "commit": "abc123",
    }))
    .unwrap();
    super::record_turn_result(&engine, run, Some("done"), None).await;
    engine.complete_run(run, completion).await.unwrap();

    let (body, linked): (String, Option<Uuid>) = sqlx::query_as(
            "select body, run_id from comments where issue_id = ? and author_type = 'agent' order by created_at limit 1",
        )
        .bind(issue)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(body.contains("Added the button."), "{body}");
    assert_eq!(linked, Some(run));

    let _ = fs::remove_dir_all(directory);
}
