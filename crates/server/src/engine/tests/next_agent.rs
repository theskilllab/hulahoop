use super::Engine;
use crate::db::Db;
use crate::services::{IssueLinkService, IssueService};
use chrono::{Duration, Utc};
use hulahoop_core::IssueStatus;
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

/// A team whose names are not the default ones: Mason and Proofer take turns
/// in To do, Binder owns In progress, and In review belongs to a person.
const INVENTED: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: @Mason, @Proofer\n\nNext: In progress\n\n## In progress\n\nUsers: @Binder\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// The workspace of [`INVENTED`]: its directory, engine, workspace and the
/// ids of Mason, Proofer and Binder.
async fn invented_team(tag: &str) -> (PathBuf, Engine, Uuid, [Uuid; 3]) {
    let directory = env::temp_dir().join(format!("hulahoop-after-turn-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let team = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
    let now = Utc::now() - Duration::seconds(30);
    for (id, name) in team.iter().zip(["Mason", "Proofer", "Binder"]) {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
            .bind(id).bind(workspace).bind(name).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    }
    let engine = Engine::new(db);
    engine.set_workflow(workspace, INVENTED).await.unwrap();
    (directory, engine, workspace, team)
}

/// A repo-less task numbered `number`, in `status`, with its turn queue and
/// served list.
async fn numbered_task(
    engine: &Engine,
    workspace: Uuid,
    number: i64,
    status: &str,
    queue: &str,
    served: &str,
) -> Uuid {
    let issue = Uuid::now_v7();
    let now = Utc::now();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, created_at, updated_at) values (?,?,null,null,?,?,'Task',?,?,?,?,?)")
        .bind(issue).bind(workspace).bind(format!("AFT-{number}")).bind(number)
        .bind(status).bind(queue).bind(served).bind(now).bind(now)
        .execute(&engine.db.pool).await.unwrap();
    issue
}

/// The name of the agent `agent_after_turn` predicts for `issue`, read in
/// `status`, once `finished` has had its turn.
async fn after(
    engine: &Engine,
    issue: Uuid,
    status: IssueStatus,
    finished: Uuid,
) -> Option<String> {
    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    engine
        .agent_after_turn(&issue, status, finished)
        .await
        .unwrap()
        .map(|agent| agent.name)
}

/// While the status still owes a turn, the next agent is the next one in its
/// queue, named as the workflow names it.
#[tokio::test]
async fn after_a_turn_the_next_queued_agent_is_named() {
    let (directory, engine, workspace, [mason, _, _]) = invented_team("queued").await;
    let issue = numbered_task(
        &engine,
        workspace,
        1,
        "todo",
        r#"["Mason","Proofer"]"#,
        "[]",
    )
    .await;

    let next = after(&engine, issue, IssueStatus::Todo, mason).await;
    assert_eq!(next.as_deref(), Some("Proofer"));

    let _ = fs::remove_dir_all(directory);
}

/// The last turn in a status hands the task over: the next agent is the
/// first one the next status names.
#[tokio::test]
async fn after_the_last_queued_turn_the_next_status_names_the_agent() {
    let (directory, engine, workspace, [mason, proofer, _]) = invented_team("handover").await;
    let served = serde_json::json!([mason.to_string()]).to_string();
    let issue = numbered_task(
        &engine,
        workspace,
        1,
        "todo",
        r#"["Mason","Proofer"]"#,
        &served,
    )
    .await;

    let next = after(&engine, issue, IssueStatus::Todo, proofer).await;
    assert_eq!(next.as_deref(), Some("Binder"));

    let _ = fs::remove_dir_all(directory);
}

/// A handover into a status a person owns has no next agent.
#[tokio::test]
async fn nobody_is_next_when_the_task_goes_to_a_person() {
    let (directory, engine, workspace, [_, _, binder]) = invented_team("person").await;
    let issue = numbered_task(&engine, workspace, 1, "in_progress", r#"["Binder"]"#, "[]").await;

    let next = after(&engine, issue, IssueStatus::InProgress, binder).await;
    assert_eq!(next, None);

    let _ = fs::remove_dir_all(directory);
}

/// A parent's status follows its sub-tasks, so no agent is next after its
/// turn.
#[tokio::test]
async fn nobody_is_next_on_a_parent() {
    let (directory, engine, workspace, [mason, _, _]) = invented_team("parent").await;
    let parent = numbered_task(
        &engine,
        workspace,
        1,
        "todo",
        r#"["Mason","Proofer"]"#,
        "[]",
    )
    .await;
    let child = numbered_task(&engine, workspace, 2, "todo", "[]", "[]").await;
    IssueLinkService::new(&engine.db)
        .place_under(child, parent, &Utc::now().to_rfc3339())
        .await
        .unwrap();

    let next = after(&engine, parent, IssueStatus::Todo, mason).await;
    assert_eq!(next, None);

    let _ = fs::remove_dir_all(directory);
}

/// The prediction writes nothing: the task's served list is as it was.
#[tokio::test]
async fn predicting_the_next_agent_changes_nothing() {
    let (directory, engine, workspace, [mason, _, _]) = invented_team("pure").await;
    let issue = numbered_task(
        &engine,
        workspace,
        1,
        "todo",
        r#"["Mason","Proofer"]"#,
        "[]",
    )
    .await;

    let _ = after(&engine, issue, IssueStatus::Todo, mason).await;
    let stored = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(stored.turn_served, "[]");
    assert_eq!(stored.status, "todo");

    let _ = fs::remove_dir_all(directory);
}
