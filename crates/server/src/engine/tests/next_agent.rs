use super::Engine;
use crate::db::Db;
use crate::services::IssueService;
use chrono::{Duration, Utc};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: @Developer, @Reviewer\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// A workspace with a Developer and a Reviewer and the workflow above. Tasks
/// have no repository, so a start needs no preflight.
async fn fixture(tag: &str) -> (PathBuf, Engine, Uuid, Uuid, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-next-agent-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (developer, reviewer) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(30);
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    }
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    (directory, engine, workspace, developer, reviewer)
}

/// A repo-less task in `status` with the given turn queue and served list.
async fn task(engine: &Engine, workspace: Uuid, status: &str, queue: &str, served: &str) -> Uuid {
    let issue = Uuid::now_v7();
    let now = Utc::now();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, created_at, updated_at) values (?,?,null,null,'NXT-1',1,'Task',?,?,?,?,?)")
        .bind(issue).bind(workspace).bind(status).bind(queue).bind(served).bind(now).bind(now)
        .execute(&engine.db.pool).await.unwrap();
    issue
}

/// The page names the agent a start without a chosen agent then runs, so
/// "Start agent" never starts someone other than the one the box shows.
#[tokio::test]
async fn the_next_agent_is_the_one_a_start_runs() {
    let (directory, engine, workspace, developer, reviewer) = fixture("start").await;
    let served = serde_json::json!([developer.to_string()]).to_string();
    let issue = task(
        &engine,
        workspace,
        "todo",
        r#"["Developer","Reviewer"]"#,
        &served,
    )
    .await;

    let next = engine
        .next_agent(&IssueService::new(&engine.db).get(issue).await.unwrap())
        .await
        .unwrap()
        .expect("the workflow names an agent for To do");
    assert_eq!(
        next.id, reviewer,
        "the Developer has served, so the Reviewer is next"
    );
    let run = engine.start_run(issue, None, None).await.unwrap();
    assert_eq!(run.agent_id, next.id);

    let _ = fs::remove_dir_all(directory);
}

/// A status whose `Users:` line names only people has no next agent.
#[tokio::test]
async fn nobody_is_next_where_the_workflow_names_nobody() {
    let (directory, engine, workspace, _, _) = fixture("nobody").await;
    let issue = task(&engine, workspace, "backlog", "[]", "[]").await;

    let next = engine
        .next_agent(&IssueService::new(&engine.db).get(issue).await.unwrap())
        .await
        .unwrap();
    assert!(next.is_none(), "{:?}", next.map(|agent| agent.name));

    let _ = fs::remove_dir_all(directory);
}

/// Once every agent in the queue has had its turn, nobody is next until a
/// person moves the task.
#[tokio::test]
async fn nobody_is_next_when_every_queued_agent_has_served() {
    let (directory, engine, workspace, developer, reviewer) = fixture("served").await;
    let served = serde_json::json!([developer.to_string(), reviewer.to_string()]).to_string();
    let issue = task(
        &engine,
        workspace,
        "todo",
        r#"["Developer","Reviewer"]"#,
        &served,
    )
    .await;

    let next = engine
        .next_agent(&IssueService::new(&engine.db).get(issue).await.unwrap())
        .await
        .unwrap();
    assert!(next.is_none(), "{:?}", next.map(|agent| agent.name));

    let _ = fs::remove_dir_all(directory);
}

/// `any` stands for the agent that has waited longest; a name stands for the
/// agent of that name, and a name nobody answers to for nobody.
#[tokio::test]
async fn any_resolves_to_the_least_recently_run_agent() {
    let (directory, engine, workspace, developer, reviewer) = fixture("any").await;
    // The Developer ran most recently, so the Reviewer has waited longest.
    let issue = task(&engine, workspace, "in_progress", "[]", "[]").await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    assert_eq!(run.agent_id, developer);

    for any in ["any", "Any", "ANY"] {
        let found = engine.turn_agent_id(workspace, Some(any)).await.unwrap();
        assert_eq!(found, Some(reviewer), "`{any}`");
    }
    assert_eq!(
        engine
            .turn_agent_id(workspace, Some("Developer"))
            .await
            .unwrap(),
        Some(developer)
    );
    assert_eq!(
        engine
            .turn_agent_id(workspace, Some("Nobody"))
            .await
            .unwrap(),
        None
    );
    assert_eq!(engine.turn_agent_id(workspace, None).await.unwrap(), None);

    let _ = fs::remove_dir_all(directory);
}
