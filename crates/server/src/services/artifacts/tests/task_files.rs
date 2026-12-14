//! A task's files are a flat list of `artifact_files` rows: every file of
//! every artifact on the task, each saying whether it is all its artifact holds.

use crate::db::Db;
use crate::engine::Engine;
use crate::gql::testing::schema_as_owner;
use crate::services::ArtifactService;
use serde_json::Value;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

async fn task(db: &Db, workspace: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'FIL-1',1,'Task','todo','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .bind(id).bind(workspace)
        .execute(&db.pool).await.unwrap();
    id
}

/// A plain upload through `createArtifact`, as the desktop sends it: no `kind`.
async fn upload(engine: &Arc<Engine>, workspace: Uuid, issue: Uuid) -> Uuid {
    let response = schema_as_owner(engine.clone()).await
        .execute(format!(
            r#"mutation {{ createArtifact(workspaceId: "{workspace}", issueId: "{issue}", title: "Upload", filename: "upload.bin", contentBase64: "aGk=") {{ id }} }}"#
        ))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    data["createArtifact"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn a_document_lists_every_file_and_an_upload_is_whole() {
    let directory = env::temp_dir().join(format!("hulahoop-task-files-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let issue = task(&db, workspace).await;
    let engine = Arc::new(Engine::new(db));
    let artifacts = ArtifactService::new(&engine.db);
    let spec = artifacts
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
    let first = artifacts
        .add_file(spec.id, "a.txt".into(), None, b"a")
        .await
        .unwrap();
    let second = artifacts
        .add_file(spec.id, "b.txt".into(), None, b"b")
        .await
        .unwrap();
    let uploaded = upload(&engine, workspace, issue).await;

    let listed = serde_json::to_value(artifacts.files_of_issue(issue).await.unwrap()).unwrap();
    let rows: Vec<(Value, Value, Value, Value)> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["id"].clone(),
                file["artifact_id"].clone(),
                file["filename"].clone(),
                file["whole"].clone(),
            )
        })
        .collect();
    let id = |id: Uuid| Value::from(id.to_string());
    assert_eq!(
        rows,
        vec![
            (id(first.id), id(spec.id), "a.txt".into(), false.into()),
            (id(second.id), id(spec.id), "b.txt".into(), false.into()),
            (id(uploaded), id(uploaded), "upload.bin".into(), true.into()),
        ]
    );
    assert_eq!(artifacts.count_files_of_issue(issue).await.unwrap(), 3);

    // The task panel reads the same list through `Issue.files`.
    let response = schema_as_owner(engine.clone()).await
        .execute(format!(
            r#"{{ issue(id: "{issue}") {{ fileCount files {{ id artifactId title filename whole }} }} }}"#
        ))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    assert_eq!(data["issue"]["fileCount"], 3);
    assert_eq!(data["issue"]["files"][0]["artifactId"], spec.id.to_string());
    assert_eq!(data["issue"]["files"][0]["title"], "Spec");
    assert_eq!(data["issue"]["files"][2]["whole"], true);
    drop(engine);
    let _ = fs::remove_dir_all(directory);
}
