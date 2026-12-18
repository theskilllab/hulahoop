use super::*;
use crate::services::testing::TestDb;

mod holds;
mod let_through;
mod place_after;
mod table;
mod underway_same_as_sql;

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

    assert_eq!(links.place_under(part, origin, AT).await.unwrap(), None);
    assert_eq!(links.place_under(part, origin, AT).await.unwrap(), None);

    assert_eq!(links.parent_of(part).await.unwrap(), Some(origin));
    assert_eq!(links.parent_of(origin).await.unwrap(), None);
    assert!(links.has_sub_tasks(origin).await.unwrap());
    assert!(!links.has_sub_tasks(alone).await.unwrap());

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
        ["TSK-2"],
        "what was split off, once; the origin is their parent"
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
    links.add_after(second, first, AT).await.unwrap();
    links.add_after(third, second, AT).await.unwrap();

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
    links.add_after(middle, first, AT).await.unwrap();
    links.add_after(last, middle, AT).await.unwrap();
    links.place_under(middle, first, AT).await.unwrap();

    links.unlink(middle).await.unwrap();

    assert_eq!(
        links.reach(last, true).await.unwrap(),
        [first],
        "the last still waits on the first"
    );
    assert!(links.reach(middle, true).await.unwrap().is_empty());
    assert_eq!(links.parent_of(middle).await.unwrap(), None);
    assert!(!links.has_sub_tasks(first).await.unwrap());
}

#[tokio::test]
async fn sub_tasks_keep_their_order_and_move_between_parents() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let parent = task(&db, workspace, 1, "todo").await;
    let other = task(&db, workspace, 2, "todo").await;
    let a = task(&db, workspace, 3, "todo").await;
    let b = task(&db, workspace, 4, "todo").await;
    let c = task(&db, workspace, 5, "todo").await;
    for child in [a, b, c] {
        links.place_under(child, parent, AT).await.unwrap();
    }
    assert_eq!(links.sub_task_ids(parent).await.unwrap(), [a, b, c]);

    links.set_order(parent, &[c, a, b]).await.unwrap();
    assert_eq!(links.sub_task_ids(parent).await.unwrap(), [c, a, b]);

    assert_eq!(links.place_under(a, other, AT).await.unwrap(), Some(parent));
    assert_eq!(links.detach(b).await.unwrap(), Some(parent));
    assert_eq!(links.detach(b).await.unwrap(), None);
    assert_eq!(links.sub_task_ids(parent).await.unwrap(), [c]);

    let batch: Vec<(Uuid, Uuid)> = links
        .sub_tasks_of(&[other, parent])
        .await
        .unwrap()
        .into_iter()
        .map(|(owner, issue)| (owner, issue.id))
        .collect();
    assert_eq!(batch.len(), 2);
    assert!(batch.contains(&(parent, c)) && batch.contains(&(other, a)));
    let parents = links.parents_of(&[a, b]).await.unwrap();
    assert_eq!(parents.len(), 1);
    assert_eq!((parents[0].0, parents[0].1.id), (a, other));
}

#[tokio::test]
async fn after_links_are_added_once_and_read_both_ways() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let first = task(&db, workspace, 1, "todo").await;
    let second = task(&db, workspace, 2, "todo").await;
    links.add_after(second, first, AT).await.unwrap();
    links.add_after(second, first, AT).await.unwrap();
    let ids = |issues: Vec<Issue>| issues.into_iter().map(|i| i.id).collect::<Vec<_>>();
    assert_eq!(ids(links.direct(second, true).await.unwrap()), [first]);
    assert_eq!(ids(links.direct(first, false).await.unwrap()), [second]);
    assert!(links.remove_after(second, first).await.unwrap());
    assert!(!links.remove_after(second, first).await.unwrap());
    assert!(links.direct(second, true).await.unwrap().is_empty());
}
