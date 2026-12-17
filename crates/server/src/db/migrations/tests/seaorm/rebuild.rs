//! Done-when 6 and the safeguards: the table rebuild written down in
//! docs/DATABASE.md keeps the children's rows, the indexes and the triggers,
//! and runs with foreign keys off (the migration refuses otherwise).

use super::migrations::{BeforeRebuild, WithRebuild, REBUILD, REBUILD_SETUP};
use super::{applied, connect, migrated_with, objects, Folder};

#[tokio::test]
async fn a_rebuilt_parent_keeps_its_rows_children_index_and_trigger() {
    let folder = Folder::new();
    let file = folder.file("rebuild.sqlite");
    migrated_with::<BeforeRebuild>(&file)
        .await
        .expect("the rows to rebuild");

    migrated_with::<WithRebuild>(&file)
        .await
        .expect("the rebuild applies over existing rows with a clean check");

    assert_eq!(
        applied(&file).await,
        vec![REBUILD_SETUP.to_string(), REBUILD.to_string()]
    );
    let mut connection = connect(&file).await;
    let shelves: Vec<(i64, String)> = sqlx::query_as("select id, name from shelves order by id")
        .fetch_all(&mut connection)
        .await
        .unwrap();
    assert_eq!(shelves, vec![(1, "one".into()), (2, "two".into())]);
    let books: Vec<(i64, i64)> = sqlx::query_as("select id, shelf_id from books order by id")
        .fetch_all(&mut connection)
        .await
        .unwrap();
    assert_eq!(
        books,
        vec![(10, 1), (11, 1), (12, 2)],
        "the children survive"
    );

    let schema = objects(&file).await;
    let find = |kind: &str, name: &str| {
        schema
            .iter()
            .find(|(t, n, _)| t == kind && n == name)
            .and_then(|(_, _, sql)| sql.clone())
    };
    assert!(
        find("table", "shelves_new").is_none(),
        "the new name is gone"
    );
    let table = find("table", "shelves").expect("shelves is there");
    assert!(table.contains("unnamed"), "the new definition: {table}");
    assert!(
        find("index", "shelves_by_name").is_some(),
        "index recreated"
    );
    assert!(
        find("trigger", "shelves_touch").is_some(),
        "trigger recreated"
    );
    let books_sql = find("table", "books").unwrap();
    assert!(
        books_sql.contains("\"shelves\"") || books_sql.contains("shelves ("),
        "the child still points at shelves: {books_sql}"
    );

    sqlx::query("update shelves set name = 'renamed' where id = 1")
        .execute(&mut connection)
        .await
        .unwrap();
    let updated: Option<i64> = sqlx::query_scalar("select updated from shelves where id = 1")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(updated, Some(1), "the recreated trigger fires");
}
