//! The repositories there were before onboarding shipped: each gets one
//! onboarding task when the server starts, and its tasks keep running.

use super::Engine;
use crate::db::Db;
use chrono::{Duration, Utc};
use std::{env, fs};
use uuid::Uuid;

/// The Developer alone has a turn; nothing names the Outsider.
const DOC: &str = "# Workflows\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// Nothing fetches at startup, so `onboard_fetched` is what files a task for a
/// repository fetched before the upgrade; a second start files nothing more,
/// and the backfilled `onboarded_at` lets its tasks start meanwhile. The
/// task's run goes to the agent the workflow names first, not to one it does
/// not name that has waited longer.
#[tokio::test]
async fn an_existing_repository_gets_one_onboarding_task_and_its_tasks_keep_running() {
    let directory = env::temp_dir().join(format!("hulahoop-onboard-upgrade-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, unfetched, agent, issue, outsider) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let then = Utc::now() - Duration::days(30);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,'Shop',?)")
        .bind(project)
        .bind(workspace)
        .bind(then)
        .execute(&db.pool)
        .await
        .unwrap();
    // As migration 0055 leaves a repository that was there before it.
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, fetched_at, onboarded_at, created_at) values (?,?,'api','/srv/api','1',?,?,?)")
        .bind(repo).bind(project).bind(then).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    // Added and never fetched: its first fetch onboards it, not the start.
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'web','/srv/web','1',?)")
        .bind(unfetched).bind(project).bind(then)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(then).bind(then).execute(&db.pool).await.unwrap();
    // Never ran, and no workflow names it.
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Outsider','pi','model-x',?,?)")
        .bind(outsider).bind(workspace).bind(then).bind(then).execute(&db.pool).await.unwrap();
    sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
        .bind(agent).bind(repo).bind(then).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,'SHOP-1',1,'Feature','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(project).bind(repo).bind(then).bind(then)
        .execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    // The Developer ran since; the Outsider never did.
    let (old, run) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'OLD-1',1,'Old','done',?,?)")
        .bind(old).bind(workspace).bind(then).bind(then).execute(&engine.db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt','/tmp','succeeded','model-x',?)")
        .bind(run).bind(old).bind(agent).bind(Utc::now() - Duration::seconds(60)).execute(&engine.db.pool).await.unwrap();

    engine.onboard_fetched().await.unwrap();
    engine.onboard_fetched().await.unwrap();
    let filed: Vec<Option<Uuid>> = sqlx::query_scalar(
        "select onboards_repo_id from issues where onboards_repo_id is not null",
    )
    .fetch_all(&engine.db.pool)
    .await
    .unwrap();
    assert_eq!(filed, [Some(repo)], "one task, for the fetched repository");
    let live: Option<Uuid> = sqlx::query_scalar(
        "select r.agent_id from runs r join issues i on i.id = r.issue_id where i.onboards_repo_id = ? and r.status in ('queued', 'running')",
    )
    .bind(repo)
    .fetch_optional(&engine.db.pool)
    .await
    .unwrap();
    assert_eq!(live, Some(agent), "the workflow's first agent onboards it");

    engine
        .start_run(issue, Some(agent), None)
        .await
        .expect("a task in an existing repository still starts");
    let _ = fs::remove_dir_all(directory);
}
