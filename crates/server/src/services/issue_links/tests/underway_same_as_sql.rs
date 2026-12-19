//! `family_underway` says what the `FAMILY_UNDERWAY` text the queue once
//! read says, for every way a family can stand.

use super::*;
use sqlx::AssertSqlSafe;

/// Whether the family of the parent `p` is underway, as the queue wrote it in
/// SQL before it read the typed rule: the reference the typed rule is held to.
const FAMILY_UNDERWAY: &str = "(p.merged_at is null and p.status not in ('done', 'cancelled')
  and exists (select 1 from issue_links fl join issues c on c.id = fl.issue_id
               where fl.linked_id = p.id and fl.kind = 'part_of'
                 and (c.merged_at is not null or c.status = 'done'
                      or exists (select 1 from runs fr where fr.issue_id = c.id and fr.started_at is not null))))";

/// A run on `issue`, claimed when `started` is true and only queued otherwise.
async fn run(db: &Db, workspace: Uuid, issue: Uuid, started: bool) {
    let (agent, run) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','m',?,?)")
        .bind(agent).bind(workspace).bind(agent.to_string()).bind(AT).bind(AT)
        .execute(&db.pool).await.unwrap();
    let (status, started_at) = if started {
        ("running", Some(AT))
    } else {
        ("queued", None)
    };
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at) values (?,?,null,?,1,'','prompt','/tmp',?,'m',?,?)")
        .bind(run).bind(issue).bind(agent).bind(status).bind(AT).bind(started_at)
        .execute(&db.pool).await.unwrap();
}

/// What the SQL text says of `parent`.
async fn as_sql(db: &Db, parent: Uuid) -> bool {
    sqlx::query_scalar(AssertSqlSafe(format!(
        "select exists(select 1 from issues p where p.id = ? and {FAMILY_UNDERWAY})"
    )))
    .bind(parent)
    .fetch_one(&db.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_typed_rule_and_the_sql_text_agree() {
    let (db, workspace) = TestDb::new("underway").await;
    let links = IssueLinkService::new(&db);

    let alone = task(&db, workspace, 1, "todo").await;

    let queued = task(&db, workspace, 2, "in_progress").await;
    let waiting = task(&db, workspace, 3, "todo").await;
    links.place_under(waiting, queued, AT).await.unwrap();
    run(&db, workspace, waiting, false).await;

    let claimed = task(&db, workspace, 4, "in_progress").await;
    let working = task(&db, workspace, 5, "in_progress").await;
    links.place_under(working, claimed, AT).await.unwrap();
    run(&db, workspace, working, true).await;

    let one_done = task(&db, workspace, 6, "in_progress").await;
    let done = task(&db, workspace, 7, "done").await;
    links.place_under(done, one_done, AT).await.unwrap();

    let finished = task(&db, workspace, 8, "done").await;
    let worked = task(&db, workspace, 9, "done").await;
    links.place_under(worked, finished, AT).await.unwrap();
    run(&db, workspace, worked, true).await;

    for (parent, expected, what) in [
        (alone, false, "a parent with no sub-task"),
        (queued, false, "a sub-task with only a queued run"),
        (claimed, true, "a sub-task with a claimed run"),
        (one_done, true, "a Done sub-task"),
        (finished, false, "a finished parent"),
    ] {
        assert_eq!(as_sql(&db, parent).await, expected, "the SQL text, {what}");
        assert_eq!(
            links.family_underway(parent).await.unwrap(),
            expected,
            "family_underway, {what}"
        );
    }
}
