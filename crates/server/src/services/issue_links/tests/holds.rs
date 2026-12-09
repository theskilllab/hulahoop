//! What the links hold back: `after` chains, siblings in one repository, and
//! a parent's standing.

use super::*;

/// Gives a task a repository, a run or `merged_at`, as the test needs.
async fn set(db: &Db, sql: &str, id: Uuid) {
    sqlx::query(sql).bind(id).execute(&db.pool).await.unwrap();
}

async fn start(db: &Db, workspace: Uuid, issue: Uuid) {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','m',?,?)")
        .bind(agent).bind(workspace).bind(agent.to_string()).bind(AT).bind(AT)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt','/tmp','running','m',?)")
        .bind(run).bind(issue).bind(agent).bind(AT)
        .execute(&db.pool).await.unwrap();
}

#[tokio::test]
async fn an_after_chain_holds_until_every_task_before_has_finished() {
    let (db, workspace) = TestDb::new("holds").await;
    let links = IssueLinkService::new(&db);
    let first = task(&db, workspace, 1, "todo").await;
    let middle = task(&db, workspace, 2, "done").await;
    let last = task(&db, workspace, 3, "todo").await;
    links.add_after(middle, first, AT).await.unwrap();
    links.add_after(last, middle, AT).await.unwrap();

    assert_eq!(
        links.held_by_after(last).await.unwrap().as_deref(),
        Some("TSK-1"),
        "a finished middle does not free the last"
    );
    set(
        &db,
        "update issues set status = 'cancelled' where id = ?",
        first,
    )
    .await;
    assert_eq!(links.held_by_after(last).await.unwrap(), None);
    assert_eq!(links.released_by(middle).await.unwrap(), [last]);
}

#[tokio::test]
async fn a_sibling_holds_only_in_its_repository_when_started_or_earlier_and_out_of_backlog() {
    let (db, workspace) = TestDb::new("holds").await;
    let links = IssueLinkService::new(&db);
    let parent = task(&db, workspace, 1, "todo").await;
    let first = task(&db, workspace, 2, "backlog").await;
    let second = task(&db, workspace, 3, "todo").await;
    let elsewhere = task(&db, workspace, 4, "todo").await;
    for child in [first, second, elsewhere] {
        links.place_under(child, parent, AT).await.unwrap();
    }
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Other','OTH',?)")
        .bind(project).bind(workspace).bind(AT)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, created_at) values (?,?,'other','/srv/other','main','1',?)")
        .bind(repo).bind(project).bind(AT)
        .execute(&db.pool).await.unwrap();
    sqlx::query("update issues set repo_id = ? where id = ?")
        .bind(repo)
        .bind(elsewhere)
        .execute(&db.pool)
        .await
        .unwrap();

    assert_eq!(
        links.held_by_sibling(second).await.unwrap(),
        None,
        "an earlier sibling in Backlog holds nothing"
    );
    set(&db, "update issues set status = 'todo' where id = ?", first).await;
    assert_eq!(
        links.held_by_sibling(second).await.unwrap().as_deref(),
        Some("TSK-2")
    );
    assert_eq!(links.held_by_sibling(first).await.unwrap(), None);
    start(&db, workspace, second).await;
    assert_eq!(
        links.held_by_sibling(first).await.unwrap().as_deref(),
        Some("TSK-3"),
        "a started sibling holds the rest"
    );
    assert_eq!(links.held_by_sibling(elsewhere).await.unwrap(), None);
    assert!(links.has_started(second).await.unwrap());
    assert_eq!(links.released_by(second).await.unwrap(), [first, elsewhere]);
}

#[tokio::test]
async fn a_parent_reads_where_its_sub_tasks_stand_and_lists_the_unstarted_ones() {
    let (db, workspace) = TestDb::new("holds").await;
    let links = IssueLinkService::new(&db);
    let parent = task(&db, workspace, 1, "todo").await;
    let merged = task(&db, workspace, 2, "in_review").await;
    let started = task(&db, workspace, 3, "todo").await;
    let waiting = task(&db, workspace, 4, "backlog").await;
    let cancelled = task(&db, workspace, 5, "cancelled").await;
    for child in [merged, started, waiting, cancelled] {
        links.place_under(child, parent, AT).await.unwrap();
    }
    set(
        &db,
        "update issues set merged_at = '2026-12-01T13:00:00+00:00' where id = ?",
        merged,
    )
    .await;
    start(&db, workspace, started).await;
    assert_eq!(links.unstarted_sub_tasks(parent).await.unwrap(), [waiting]);
    assert_eq!(links.parents().await.unwrap(), [parent]);

    let standings = |rows: Vec<SubStanding>| -> Vec<(String, String, bool)> {
        rows.into_iter()
            .map(|row| (row.issue_key, row.status, row.worked))
            .collect()
    };
    let row = |key: &str, status: &str, worked: bool| (key.to_string(), status.to_string(), worked);
    assert_eq!(
        standings(links.sub_task_standings(parent).await.unwrap()),
        [
            row("TSK-2", "in_review", false),
            row("TSK-3", "todo", false),
            row("TSK-4", "backlog", false),
            row("TSK-5", "cancelled", false),
        ],
        "a queued run is not work"
    );
    run_on(&db, workspace, waiting, "running", true).await;
    assert!(
        links.sub_task_standings(parent).await.unwrap()[2].worked,
        "a claimed run is"
    );
}

/// A run on `issue` in `status`, claimed (`started_at` set) or not.
async fn run_on(db: &Db, workspace: Uuid, issue: Uuid, status: &str, claimed: bool) {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','m',?,?)")
        .bind(agent).bind(workspace).bind(agent.to_string()).bind(AT).bind(AT)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at) values (?,?,null,?,1,'','prompt','/tmp',?,'m',?,?)")
        .bind(run).bind(issue).bind(agent).bind(status).bind(AT).bind(claimed.then_some(AT))
        .execute(&db.pool).await.unwrap();
}

/// A family is underway once a sub-task was worked on: a claimed run, or
/// merged or Done. A queued run alone does not count, every queued sub-task
/// has one.
#[tokio::test]
async fn a_family_is_underway_once_a_sub_task_was_worked_on() {
    let (db, workspace) = TestDb::new("holds").await;
    let links = IssueLinkService::new(&db);
    let parent = task(&db, workspace, 1, "todo").await;
    let first = task(&db, workspace, 2, "todo").await;
    let second = task(&db, workspace, 3, "todo").await;
    let dropped = task(&db, workspace, 4, "cancelled").await;
    let alone = task(&db, workspace, 5, "todo").await;
    for child in [first, second, dropped] {
        links.place_under(child, parent, AT).await.unwrap();
    }
    run_on(&db, workspace, first, "queued", false).await;
    assert!(
        !links.family_underway(parent).await.unwrap(),
        "a queued run is not work done, nor a sub-task cancelled before any run"
    );
    assert!(!links.family_underway(alone).await.unwrap(), "no family");

    run_on(&db, workspace, second, "running", true).await;
    assert!(
        links.family_underway(parent).await.unwrap(),
        "a claimed run"
    );
}

#[tokio::test]
async fn a_merged_or_done_sub_task_makes_its_family_underway_until_the_parent_finishes() {
    let (db, workspace) = TestDb::new("holds").await;
    let links = IssueLinkService::new(&db);
    let parent = task(&db, workspace, 1, "todo").await;
    let merged = task(&db, workspace, 2, "in_review").await;
    let other_parent = task(&db, workspace, 3, "in_progress").await;
    let done = task(&db, workspace, 4, "done").await;
    links.place_under(merged, parent, AT).await.unwrap();
    links.place_under(done, other_parent, AT).await.unwrap();
    assert!(!links.family_underway(parent).await.unwrap());
    assert!(links.family_underway(other_parent).await.unwrap(), "Done");

    set(
        &db,
        "update issues set merged_at = '2026-12-01T13:00:00+00:00' where id = ?",
        merged,
    )
    .await;
    assert!(links.family_underway(parent).await.unwrap(), "merged");

    set(
        &db,
        "update issues set status = 'done' where id = ?",
        parent,
    )
    .await;
    assert!(!links.family_underway(parent).await.unwrap(), "parent Done");
    set(
        &db,
        "update issues set status = 'cancelled' where id = ?",
        other_parent,
    )
    .await;
    assert!(
        !links.family_underway(other_parent).await.unwrap(),
        "parent Cancelled"
    );
}
