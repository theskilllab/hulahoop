//! `place_after`: a new sub-task goes right after a sibling, and every
//! position is written again from 0.

use super::*;

/// A parent with `count` sub-tasks placed in order; returns the parent and
/// its sub-tasks.
async fn family(db: &Db, workspace: Uuid, count: i64) -> (Uuid, Vec<Uuid>) {
    let links = IssueLinkService::new(db);
    let parent = task(db, workspace, 1, "todo").await;
    let mut subs = vec![];
    for number in 0..count {
        let sub = task(db, workspace, 10 + number, "todo").await;
        links.place_under(sub, parent, AT).await.unwrap();
        subs.push(sub);
    }
    (parent, subs)
}

async fn positions(db: &Db, parent: Uuid) -> Vec<(Uuid, i64)> {
    sqlx::query_as(
        "select issue_id, position from issue_links where linked_id = ? and kind = 'part_of' order by position",
    )
    .bind(parent)
    .fetch_all(&db.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_new_sub_task_goes_right_after_its_sibling_and_positions_count_from_0() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let (parent, subs) = family(&db, workspace, 3).await;
    let (k2, k3) = (
        task(&db, workspace, 20, "todo").await,
        task(&db, workspace, 21, "todo").await,
    );

    links.place_after(k2, parent, subs[1], AT).await.unwrap();
    links.place_after(k3, parent, k2, AT).await.unwrap();

    assert_eq!(
        positions(&db, parent).await,
        [(subs[0], 0), (subs[1], 1), (k2, 2), (k3, 3), (subs[2], 4)]
    );
    assert_eq!(links.parent_of(k3).await.unwrap(), Some(parent));
}

#[tokio::test]
async fn gaps_and_ties_are_rewritten_in_order() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let (parent, subs) = family(&db, workspace, 3).await;
    for (sub, position) in [(subs[0], 4), (subs[1], 9), (subs[2], 9)] {
        sqlx::query("update issue_links set position = ? where issue_id = ? and kind = 'part_of'")
            .bind(position)
            .bind(sub)
            .execute(&db.pool)
            .await
            .unwrap();
    }
    let order = links.sub_task_ids(parent).await.unwrap();
    let piece = task(&db, workspace, 20, "todo").await;

    links
        .place_after(piece, parent, order[0], AT)
        .await
        .unwrap();

    assert_eq!(
        positions(&db, parent).await,
        [(order[0], 0), (piece, 1), (order[1], 2), (order[2], 3)]
    );
}

#[tokio::test]
async fn a_missing_sibling_puts_it_last() {
    let (db, workspace) = TestDb::new("links").await;
    let links = IssueLinkService::new(&db);
    let (parent, subs) = family(&db, workspace, 2).await;
    let stranger = task(&db, workspace, 30, "todo").await;
    let piece = task(&db, workspace, 20, "todo").await;

    links
        .place_after(piece, parent, stranger, AT)
        .await
        .unwrap();

    assert_eq!(
        positions(&db, parent).await,
        [(subs[0], 0), (subs[1], 1), (piece, 2)]
    );
}
