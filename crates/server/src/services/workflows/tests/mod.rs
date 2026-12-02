use super::*;
use crate::services::testing::TestDb;

#[tokio::test]
async fn a_saved_document_replaces_the_one_before() {
    let (db, workspace) = TestDb::new("workflows").await;
    let workflows = WorkflowService::new(&db);
    assert_eq!(workflows.find(workspace).await.unwrap(), None);

    workflows.save(workspace, "# first").await.unwrap();
    workflows.save(workspace, "# second").await.unwrap();

    let (source, saved_at) = workflows.find(workspace).await.unwrap().unwrap();
    assert_eq!(source, "# second");
    assert!(saved_at.is_some());
}
