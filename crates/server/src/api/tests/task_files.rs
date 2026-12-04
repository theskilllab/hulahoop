//! Every file a task's artifacts hold reaches the run, each by its own id and
//! path in the artifact store.

use super::claim_spec::{input_of, plan_fixture};
use crate::services::ArtifactService;
use std::fs;
use std::path::PathBuf;

#[tokio::test]
async fn run_input_carries_every_file_of_a_task_document() {
    let (directory, engine, workspace, issue, developer, artifacts) =
        plan_fixture("task-files").await;
    let store = ArtifactService::new(&engine.db);
    let spec = store
        .create_document(
            workspace,
            "Spec".into(),
            "spec".into(),
            "# Spec".into(),
            Some(issue),
            None,
            "You".into(),
            false,
        )
        .await
        .unwrap();
    let first = store
        .add_file(spec.id, "a.txt".into(), None, b"first")
        .await
        .unwrap();
    let second = store
        .add_file(spec.id, "b.txt".into(), None, b"second")
        .await
        .unwrap();

    let input = input_of(&engine, developer, &artifacts).await;

    let files = input["files"].as_array().unwrap();
    let listed: Vec<(String, String, String)> = files
        .iter()
        .map(|file| {
            (
                file["id"].as_str().unwrap().to_string(),
                file["title"].as_str().unwrap().to_string(),
                file["filename"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        vec![
            (first.id.to_string(), "Spec".into(), "a.txt".into()),
            (second.id.to_string(), "Spec".into(), "b.txt".into()),
        ]
    );
    for (file, bytes) in files.iter().zip(["first", "second"]) {
        let path = PathBuf::from(file["path"].as_str().unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }

    let _ = fs::remove_dir_all(directory);
}
