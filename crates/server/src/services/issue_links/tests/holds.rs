//! What the links hold back: `after` chains, siblings in one repository, and
//! a parent's standing.

use super::*;

/// Gives a task a repository, a run or `merged_at`, as the test needs.
async fn set(db: &Db, sql: &'static str, id: Uuid) {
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

/// A project with one repository per name, for siblings that chose.
async fn repos(db: &Db, workspace: Uuid, names: &[&str]) -> Vec<Uuid> {
    let project = Uuid::now_v7();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Other','OTH',?)")
        .bind(project).bind(workspace).bind(AT)
        .execute(&db.pool).await.unwrap();
    let mut ids = Vec::new();
    for name in names {
        let repo = Uuid::now_v7();
        sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, created_at) values (?,?,?,?,'main','1',?)")
            .bind(repo).bind(project).bind(name).bind(format!("/srv/{name}")).bind(AT)
            .execute(&db.pool).await.unwrap();
        ids.push(repo);
    }
    ids
}

async fn give_repo(db: &Db, issue: Uuid, repo: Option<Uuid>) {
    sqlx::query("update issues set repo_id = ? where id = ?")
        .bind(repo)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();
}

/// Changed for the new rule: `elsewhere` used to have a repository while
/// `first` and `second` had none, which a sibling with no repository now
/// matches. They get one repository and `elsewhere` another.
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
    let repo = repos(&db, workspace, &["one", "other"]).await;
    give_repo(&db, first, Some(repo[0])).await;
    give_repo(&db, second, Some(repo[0])).await;
    give_repo(&db, elsewhere, Some(repo[1])).await;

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

/// A sibling with no repository may still choose any, so it matches every
/// sibling, both ways; only two that chose differently run side by side.
#[tokio::test]
async fn a_sibling_with_no_repository_matches_every_sibling() {
    let (db, workspace) = TestDb::new("holds").await;
    let links = IssueLinkService::new(&db);
    let parent = task(&db, workspace, 1, "todo").await;
    let first = task(&db, workspace, 2, "todo").await;
    let second = task(&db, workspace, 3, "todo").await;
    for child in [first, second] {
        links.place_under(child, parent, AT).await.unwrap();
    }
    let repo = repos(&db, workspace, &["one", "other"]).await;

    give_repo(&db, first, Some(repo[0])).await;
    assert_eq!(
        links.held_by_sibling(second).await.unwrap().as_deref(),
        Some("TSK-2"),
        "the earlier one chose; the later one, with none, still waits"
    );
    give_repo(&db, first, None).await;
    give_repo(&db, second, Some(repo[1])).await;
    assert_eq!(
        links.held_by_sibling(second).await.unwrap().as_deref(),
        Some("TSK-2"),
        "the earlier one has none and may still choose the later one's"
    );
    give_repo(&db, first, Some(repo[0])).await;
    assert_eq!(
        links.held_by_sibling(second).await.unwrap(),
        None,
        "both chose, differently"
    );
}

/// D2: of an earlier and a later sibling in one repository, exactly one
/// waits for the other, whichever of them has a run.
#[tokio::test]
async fn siblings_never_wait_for_each_other() {
    let (db, workspace) = TestDb::new("holds").await;
    let links = IssueLinkService::new(&db);
    let repo = repos(&db, workspace, &["one"]).await[0];
    // (earlier ran, later ran, the one that waits: true for the later)
    let cases = [
        (false, false, true),
        (true, false, true),
        (false, true, false),
        (true, true, true),
    ];
    for (n, (earlier_ran, later_ran, later_waits)) in cases.into_iter().enumerate() {
        let base = 10 * (n as i64 + 1);
        let parent = task(&db, workspace, base, "todo").await;
        let earlier = task(&db, workspace, base + 1, "todo").await;
        let later = task(&db, workspace, base + 2, "todo").await;
        for child in [earlier, later] {
            links.place_under(child, parent, AT).await.unwrap();
            give_repo(&db, child, Some(repo)).await;
        }
        if earlier_ran {
            start(&db, workspace, earlier).await;
        }
        if later_ran {
            start(&db, workspace, later).await;
        }
        let (earlier_key, later_key) = (format!("TSK-{}", base + 1), format!("TSK-{}", base + 2));
        let (on_earlier, on_later) = (
            links.held_by_sibling(earlier).await.unwrap(),
            links.held_by_sibling(later).await.unwrap(),
        );
        let case = format!("earlier ran: {earlier_ran}, later ran: {later_ran}");
        if later_waits {
            assert_eq!(on_later, Some(earlier_key), "{case}");
            assert_eq!(on_earlier, None, "{case}");
        } else {
            assert_eq!(on_earlier, Some(later_key), "{case}");
            assert_eq!(on_later, None, "{case}");
        }
    }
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
