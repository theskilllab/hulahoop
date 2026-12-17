//! Done-when 3 (the foreign-key check): a SeaORM migration that leaves a row
//! pointing at a missing parent stops the start, as a SQL one does.

use super::migrations::LeavesDangling;
use super::{migrated_with, Folder};

#[tokio::test]
async fn a_dangling_reference_left_by_a_seaorm_migration_refuses_to_start() {
    let folder = Folder::new();
    let file = folder.file("dangling.sqlite");

    let error = migrated_with::<LeavesDangling>(&file)
        .await
        .expect_err("the check after the run catches the orphan");

    let message = format!("{error:#}");
    assert!(
        message.contains("point at missing parents"),
        "not the foreign-key check's refusal: {message}"
    );
    assert!(message.contains("t_child"), "{message}");
}
