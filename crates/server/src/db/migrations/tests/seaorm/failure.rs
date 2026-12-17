//! Done-when 4: a failing SeaORM migration leaves the database as it was and
//! the error names it.

use super::migrations::{GoodOnly, GoodThenFailing, FAILING, GOOD};
use super::{applied, migrated_with, objects, Folder};

#[tokio::test]
async fn a_failing_migration_is_named_and_leaves_what_came_before() {
    let folder = Folder::new();
    let expected = folder.file("good.sqlite");
    migrated_with::<GoodOnly>(&expected)
        .await
        .expect("good alone");

    let file = folder.file("failing.sqlite");
    let error = migrated_with::<GoodThenFailing>(&file)
        .await
        .expect_err("the failing migration fails the run");

    let message = format!("{error:#}");
    assert!(
        message.contains(FAILING),
        "the error does not name the migration that failed: {message}"
    );
    assert!(
        !message.contains(GOOD),
        "the error names a migration that succeeded: {message}"
    );
    assert_eq!(applied(&file).await, vec![GOOD.to_string()]);
    assert_eq!(
        objects(&file).await,
        objects(&expected).await,
        "the failing migration's table stayed behind"
    );
}

#[tokio::test]
async fn running_again_after_a_failure_changes_nothing() {
    let folder = Folder::new();
    let file = folder.file("again.sqlite");
    let _ = migrated_with::<GoodThenFailing>(&file).await;
    let (schema, rows) = (objects(&file).await, applied(&file).await);

    let error = migrated_with::<GoodThenFailing>(&file)
        .await
        .expect_err("still failing");

    assert!(format!("{error:#}").contains(FAILING), "{error:#}");
    assert_eq!(objects(&file).await, schema);
    assert_eq!(applied(&file).await, rows);
}
