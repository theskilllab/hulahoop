//! `releaseAccess(repoId)`: whether the GitHub App may publish to a
//! repository, and the first thing it lacks when it may not.

use super::{world, World};
use serde_json::{json, Value};
use uuid::Uuid;

const QUERY: &str = "query($id: ID!) { releaseAccess(repoId: $id) { canPublish missing } }";

async fn access(w: &World, repo: impl ToString) -> Result<Value, String> {
    Ok(w.gql(QUERY, json!({ "id": repo.to_string() })).await?["releaseAccess"].clone())
}

fn lacks(missing: &str) -> Value {
    json!({ "canPublish": false, "missing": missing })
}

#[tokio::test]
async fn a_repository_without_a_github_remote_lacks_the_remote() {
    let w = world().await;
    w.connect_app().await;
    w.fake.lock().unwrap().installation = Some(json!({ "contents": "write" }));
    assert_eq!(access(&w, w.local).await.unwrap(), lacks("GitHub remote"));
}

#[tokio::test]
async fn no_stored_app_lacks_the_connection() {
    let w = world().await;
    w.fake.lock().unwrap().installation = Some(json!({ "contents": "write" }));
    assert_eq!(access(&w, w.app).await.unwrap(), lacks("GitHub connection"));
}

#[tokio::test]
async fn an_app_not_installed_on_the_repository_lacks_the_installation() {
    let w = world().await;
    w.connect_app().await;
    assert_eq!(
        access(&w, w.app).await.unwrap(),
        lacks("Installation on acme/app")
    );
}

#[tokio::test]
async fn read_only_contents_lack_contents_write() {
    let w = world().await;
    w.connect_app().await;
    w.fake.lock().unwrap().installation =
        Some(json!({ "contents": "read", "metadata": "read", "pull_requests": "write" }));
    assert_eq!(access(&w, w.app).await.unwrap(), lacks("Contents write"));
}

#[tokio::test]
async fn contents_write_may_publish() {
    let w = world().await;
    w.connect_app().await;
    w.fake.lock().unwrap().installation = Some(json!({ "contents": "write", "metadata": "read" }));
    assert_eq!(
        access(&w, w.app).await.unwrap(),
        json!({ "canPublish": true, "missing": null })
    );
    let installation_reads = w
        .fake
        .lock()
        .unwrap()
        .seen
        .iter()
        .filter(|(method, path)| method == "GET" && path == "/repos/acme/app/installation")
        .count();
    assert_eq!(installation_reads, 1);
}

#[tokio::test]
async fn github_failing_on_the_installation_is_an_error_not_a_missing() {
    let w = world().await;
    w.connect_app().await;
    w.fake.lock().unwrap().installation = Some(json!({ "contents": "write" }));
    assert_eq!(
        access(&w, w.app).await.unwrap(),
        json!({ "canPublish": true, "missing": null })
    );

    w.fake.lock().unwrap().installation_down = true;
    let error = access(&w, w.app).await.unwrap_err();
    assert_ne!(error, "no such repository");
}

#[tokio::test]
async fn a_stranger_and_an_unknown_id_find_no_such_repository() {
    let w = world().await;
    w.connect_app().await;
    w.fake.lock().unwrap().installation = Some(json!({ "contents": "write" }));
    let stranger = w.stranger().await;
    assert_eq!(
        w.gql_as(stranger, QUERY, json!({ "id": w.app.to_string() }))
            .await
            .unwrap_err(),
        "no such repository"
    );
    assert_eq!(
        access(&w, Uuid::now_v7()).await.unwrap_err(),
        "no such repository"
    );
    assert_eq!(
        access(&w, "not-a-uuid").await.unwrap_err(),
        "no such repository"
    );
}
