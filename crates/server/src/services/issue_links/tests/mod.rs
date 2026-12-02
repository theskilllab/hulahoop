use super::*;
use crate::services::testing::TestDb;

/// A database and a way to file bare tasks in its workspace.
async fn task(db: &Db, workspace: Uuid, number: i64, status: &str) -> Uuid {
    let id = Uuid::now_v7();
    let at = format!("2026-12-01T10:{number:02}:00+00:00");
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,'Task',?,?,?)")
        .bind(id).bind(workspace).bind(format!("TSK-{number}")).bind(number).bind(status).bind(&at).bind(&at)
        .execute(&db.pool).await.unwrap();
    id
}

const AT: &str = "2026-12-01T12:00:00+00:00";

#[tokio::test]
async fn a_split_knows_its_origin_and_its_members() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let origin = task(&db, workspace, 1, "in_progress").await;
    let part = task(&db, workspace, 2, "backlog").await;
    let alone = task(&db, workspace, 3, "backlog").await;

    links.link(part, origin, "split_from", AT).await.unwrap();
    links.link(part, origin, "split_from", AT).await.unwrap();

    assert_eq!(links.split_from(part).await.unwrap(), Some(origin));
    assert_eq!(links.split_from(origin).await.unwrap(), None);
    assert!(links.has_splits(origin).await.unwrap());
    assert!(!links.has_splits(alone).await.unwrap());

    let mut keys: Vec<String> = links
        .members(origin)
        .await
        .unwrap()
        .into_iter()
        .map(|member| member.sibling.key)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        ["TSK-1", "TSK-2"],
        "the origin and what was split off, once each"
    );
    assert_eq!(
        links.split_for_repo(origin, Uuid::now_v7()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn the_merge_order_is_walked_both_ways_and_skips_settled_tasks_only_in_keys() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let first = task(&db, workspace, 1, "cancelled").await;
    let second = task(&db, workspace, 2, "in_progress").await;
    let third = task(&db, workspace, 3, "backlog").await;
    links.link(second, first, "after", AT).await.unwrap();
    links.link(third, second, "after", AT).await.unwrap();

    let mut before = links.reach(third, true).await.unwrap();
    before.sort();
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(before, expected, "settled tasks are still reached");
    assert_eq!(links.reach(first, false).await.unwrap().len(), 2);

    assert_eq!(links.unsettled_keys(third, true).await.unwrap(), ["TSK-2"]);
    assert_eq!(
        links.unsettled_keys(first, false).await.unwrap(),
        ["TSK-2", "TSK-3"]
    );
}

#[tokio::test]
async fn taking_a_task_out_bridges_the_order_around_it() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let first = task(&db, workspace, 1, "todo").await;
    let middle = task(&db, workspace, 2, "todo").await;
    let last = task(&db, workspace, 3, "todo").await;
    links.link(middle, first, "after", AT).await.unwrap();
    links.link(last, middle, "after", AT).await.unwrap();
    links.link(middle, first, "split_from", AT).await.unwrap();

    links.unlink(middle).await.unwrap();

    assert_eq!(
        links.reach(last, true).await.unwrap(),
        [first],
        "the last still waits on the first"
    );
    assert!(links.reach(middle, true).await.unwrap().is_empty());
    assert_eq!(links.split_from(middle).await.unwrap(), None);
    assert!(!links.has_splits(first).await.unwrap());
}
