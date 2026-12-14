//! A repository's releases read through GraphQL, from the history a fetch
//! reports: `Repo.releases` and `Repo.releasePreview`.

use super::empty_repo::{world, World};
use crate::db::now_rfc3339;
use serde_json::{json, Value};
use uuid::Uuid;

/// The commit at `position` on the test line.
fn commit(position: i64) -> String {
    format!("{position:07x}{}", "a".repeat(33))
}

/// A fetch result reporting the line `c1..c<length>` and `tags`.
fn fetched(length: i64, tags: &[(&str, i64)]) -> Value {
    let tags: Vec<Value> = tags
        .iter()
        .map(|(name, at)| json!({ "name": name, "revision": commit(*at), "tagged_at": "2026-12-01T10:00:00Z" }))
        .collect();
    json!({
        "base_revision": commit(length),
        "history": { "from": 1, "commits": (1..=length).map(commit).collect::<Vec<_>>(), "tags": tags },
    })
}

impl World {
    /// A Done task of `repo` merged as `merge`, returning its key. Its
    /// number is kept clear of the onboarding task the fetch files.
    async fn done(&self, repo: Uuid, number: i64, merge: &str) -> String {
        let key = format!("REL-{number}");
        let now = now_rfc3339();
        sqlx::query(
            "insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, merge_revision, created_at, updated_at)
             select ?, workspace_id, id, ?, ?, ?, 'Task', 'done', ?, ?, ? from projects where id = ?",
        )
        .bind(Uuid::now_v7())
        .bind(repo)
        .bind(&key)
        .bind(100 + number)
        .bind(merge)
        .bind(&now)
        .bind(&now)
        .bind(self.project)
        .execute(&self.engine.db.pool)
        .await
        .unwrap();
        key
    }

    async fn releases(&self, fields: &str) -> Value {
        let project = self.project;
        let data = self
            .gql(format!(
                r#"{{ repos(projectId: "{project}") {{ {fields} }} }}"#
            ))
            .await
            .unwrap_or_else(|error| panic!("repos was refused: {error}"));
        data["repos"][0].clone()
    }
}

fn keys(tasks: &Value) -> Vec<String> {
    tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["issue"]["key"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn releases_and_a_preview_are_read_from_the_fetched_history() {
    let w = world(None).await;
    let repo = w.link("app", "/srv/app", None).await;
    w.finish_fetch(repo, fetched(10, &[("v0.1.2", 3), ("v0.1.3", 6)]), None)
        .await;
    let first = w.done(repo, 1, &commit(2)).await;
    let between = w.done(repo, 2, &commit(4)).await;
    let after = w.done(repo, 3, &commit(8)).await;
    let latest = w.done(repo, 4, &commit(10)).await;

    let read = w
        .releases(&format!(
            r#"releases {{ known suggestedVersion
                 releases {{ tag revision prerelease taggedAt previousTag tasks {{ issue {{ key }} mergeRevision onBase }} }}
                 unreleased {{ issue {{ key }} onBase }} }}
               releasePreview(commit: "{}") {{ revision previousTag suggestedVersion tasks {{ issue {{ key }} }} }}"#,
            &commit(9)[..7]
        ))
        .await;

    let releases = &read["releases"];
    assert_eq!(releases["known"], true);
    assert_eq!(releases["suggestedVersion"], "v0.1.4");
    assert_eq!(releases["releases"][0]["tag"], "v0.1.3");
    assert_eq!(releases["releases"][0]["previousTag"], "v0.1.2");
    assert_eq!(releases["releases"][0]["prerelease"], false);
    assert!(releases["releases"][0]["taggedAt"].is_string());
    assert_eq!(keys(&releases["releases"][0]["tasks"]), [between]);
    assert_eq!(keys(&releases["releases"][1]["tasks"]), [first]);
    assert_eq!(keys(&releases["unreleased"]), [after.clone(), latest]);
    let preview = &read["releasePreview"];
    assert_eq!(preview["revision"], commit(9));
    assert_eq!(preview["previousTag"], "v0.1.3");
    assert_eq!(keys(&preview["tasks"]), [after]);
}

#[tokio::test]
async fn a_preview_at_the_base_branch_writes_notes_without_the_left_out_tasks() {
    let w = world(None).await;
    let repo = w.link("app", "/srv/app", None).await;
    w.finish_fetch(repo, fetched(4, &[("v0.1.0", 1)]), None)
        .await;
    w.done(repo, 1, &commit(2)).await;
    w.done(repo, 2, &commit(3)).await;
    let left_out: Uuid = sqlx::query_scalar("select id from issues where issue_key = 'REL-2'")
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();

    let read = w
        .gql(format!(
            r#"{{ repo(id: "{repo}") {{ releasePreview(commit: "main", leftOut: ["{left_out}"]) {{ revision notes tasks {{ issue {{ key }} }} }} }} }}"#
        ))
        .await
        .unwrap_or_else(|error| panic!("repo was refused: {error}"));

    let preview = &read["repo"]["releasePreview"];
    assert_eq!(preview["revision"], commit(4));
    assert_eq!(keys(&preview["tasks"]), ["REL-1", "REL-2"]);
    assert_eq!(preview["notes"], "- Task");
}

#[tokio::test]
async fn the_stored_fetch_result_leaves_the_line_out() {
    let w = world(None).await;
    let repo = w.link("app", "/srv/app", None).await;
    w.finish_fetch(repo, fetched(3, &[("v1.0.0", 2)]), None)
        .await;

    let stored: String = sqlx::query_scalar(
        "select result from runner_jobs where repo_id = ? and kind = 'fetch' and status = 'succeeded'",
    )
    .bind(repo)
    .fetch_one(&w.engine.db.pool)
    .await
    .unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert!(stored["history"].get("commits").is_none());
    assert_eq!(stored["history"]["commit_count"], 3);
    assert_eq!(stored["history"]["tags"][0]["name"], "v1.0.0");
}

#[tokio::test]
async fn a_fetch_without_history_records_nothing_and_a_preview_is_refused() {
    let w = world(None).await;
    let repo = w.link("app", "/srv/app", None).await;
    w.finish_fetch(repo, json!({ "base_revision": commit(1) }), None)
        .await;

    let read = w
        .releases("releases { known releases { tag } unreleased { onBase } suggestedVersion }")
        .await;
    assert_eq!(read["releases"]["known"], false);
    assert_eq!(read["releases"]["releases"], json!([]));
    assert!(read["releases"]["suggestedVersion"].is_null());
    let project = w.project;
    let refused = w
        .gql(format!(
            r#"{{ repos(projectId: "{project}") {{ releasePreview {{ revision }} }} }}"#
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("as of the last fetch"), "{refused}");
}

#[tokio::test]
async fn a_new_url_forgets_the_recorded_history() {
    let w = world(None).await;
    let repo = w.link("app", "/srv/app", None).await;
    w.finish_fetch(repo, fetched(3, &[("v1.0.0", 2)]), None)
        .await;

    w.gql(format!(
        r#"mutation {{ updateRepo(id: "{repo}", remoteUrl: "/srv/other") {{ id }} }}"#
    ))
    .await
    .unwrap();

    let read = w.releases("releases { known releases { tag } }").await;
    assert_eq!(read["releases"]["known"], false);
    assert_eq!(read["releases"]["releases"], json!([]));
}
