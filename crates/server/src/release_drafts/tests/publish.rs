//! `publishRelease`: the one `POST` GitHub is sent as the App, what each of
//! its answers leaves on the release, and who may press it.

use super::{commit, keys, world, OnPost, World};
use crate::github::GithubError;
use crate::release_drafts::publish::{answer_of, Answer};
use crate::services::releases::{RecordedTag, ReleaseHistoryService};
use anyhow::anyhow;
use chrono::Utc;
use serde_json::{json, Value};
use uuid::Uuid;

const PUBLISHED: &str = "a published release cannot be changed";
const UNANSWERED: &str =
    "the last publish got no answer from GitHub; publish again to find out whether it was made";

/// A saved draft of `app` at `main` (c8); its id.
async fn draft(w: &World, version: &str, extra: Value) -> Value {
    w.create(w.new_release(version, extra)).await.unwrap()["id"].clone()
}

fn url(tag: &str) -> String {
    format!("https://github.test/acme/app/releases/tag/{tag}")
}

fn unanswered_error(version: &str) -> String {
    format!("GitHub did not answer, so it is not known whether {version} was made. Publish again to check.")
}

async fn stored_notes(w: &World, id: &Value) -> Option<String> {
    let id: Uuid = id.as_str().unwrap().parse().unwrap();
    sqlx::query_scalar("select notes from releases where id = ?")
        .bind(id)
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn publishing_sends_one_post_and_leaves_a_published_read_only_release() {
    let w = world().await;
    w.connect_publisher().await;
    let id = draft(
        &w,
        "v0.2.0",
        json!({ "name": "Spring", "prerelease": true }),
    )
    .await;
    w.update(&id, json!({ "notes": "Search and login." }))
        .await
        .unwrap();
    let fetches = w.fetches(w.app).await;

    let published = w.publish(&id).await.unwrap();
    assert_eq!(
        w.posts(),
        [json!({
            "tag_name": "v0.2.0",
            "target_commitish": commit(8),
            "name": "Spring",
            "body": "Search and login.",
            "prerelease": true,
            "draft": false,
        })]
    );
    assert_eq!(published["status"], "PUBLISHED");
    assert_eq!(published["githubUrl"], url("v0.2.0"));
    assert!(published["publishedAt"].is_string());
    assert_eq!(published["publishError"], Value::Null);
    assert_eq!(published["publishUnanswered"], false);
    assert_eq!(w.read(&id).await, published);
    assert_eq!(w.fetches(w.app).await, fetches + 1, "a fetch is queued");
    assert_eq!(
        w.update(&id, json!({ "name": "Later" })).await.unwrap_err(),
        PUBLISHED
    );
    assert_eq!(w.delete(&id).await.unwrap_err(), PUBLISHED);

    let nameless = draft(&w, "v0.3.0", json!({})).await;
    w.publish(&nameless).await.unwrap();
    let post = &w.posts()[1];
    assert_eq!(post["name"], "v0.3.0", "no name sends the version");
    assert_eq!(post["prerelease"], false);
}

#[tokio::test]
async fn unedited_notes_are_published_as_the_prefill_and_stored() {
    let w = world().await;
    w.connect_publisher().await;
    let id = draft(&w, "v0.2.0", json!({})).await;
    assert_eq!(stored_notes(&w, &id).await, None);

    let published = w.publish(&id).await.unwrap();
    let prefill = "- Add search (#11)\n- Fix login";
    assert_eq!(w.posts()[0]["body"], prefill);
    assert_eq!(published["notes"], prefill);
    assert_eq!(stored_notes(&w, &id).await.as_deref(), Some(prefill));
}

#[tokio::test]
async fn the_token_names_the_one_repository_and_asks_workflows_write_only_when_granted() {
    let w = world().await;
    w.connect_publisher().await;
    let first = draft(&w, "v0.2.0", json!({})).await;
    w.publish(&first).await.unwrap();

    w.fake.lock().unwrap().installation =
        Some(json!({ "contents": "write", "metadata": "read", "workflows": "write" }));
    let second = draft(&w, "v0.3.0", json!({})).await;
    w.publish(&second).await.unwrap();

    assert_eq!(
        w.fake.lock().unwrap().token_requests,
        [
            json!({
                "repositories": ["app"],
                "permissions": { "contents": "write", "metadata": "read" },
            }),
            json!({
                "repositories": ["app"],
                "permissions": { "contents": "write", "metadata": "read", "workflows": "write" },
            }),
        ]
    );
}

#[tokio::test]
async fn without_contents_write_nothing_is_asked_and_the_draft_says_so() {
    let w = world().await;
    w.connect_app().await;
    w.fake.lock().unwrap().installation = Some(json!({ "contents": "read", "metadata": "read" }));
    let id = draft(&w, "v0.2.0", json!({})).await;

    let release = w.publish(&id).await.unwrap();
    assert_eq!(release["status"], "DRAFT");
    assert_eq!(
        release["publishError"],
        "The GitHub connection is missing Contents write, so it cannot create the tag."
    );
    assert_eq!(release["publishUnanswered"], false);
    assert!(w.posts().is_empty());
    assert!(w.fake.lock().unwrap().token_requests.is_empty());
}

#[tokio::test]
async fn a_version_that_became_a_tag_on_github_is_not_posted() {
    let w = world().await;
    w.connect_publisher().await;
    let id = draft(&w, "v0.2.0", json!({})).await;
    w.fake
        .lock()
        .unwrap()
        .tags
        .insert("v0.2.0".into(), commit(8));

    let release = w.publish(&id).await.unwrap();
    assert!(w.posts().is_empty());
    assert_eq!(release["status"], "DRAFT");
    assert_eq!(
        release["publishError"],
        "`v0.2.0` is already a tag on acme/app."
    );
    assert_eq!(release["publishUnanswered"], false);
}

#[tokio::test]
async fn a_refusal_leaves_an_editable_draft_with_githubs_reason() {
    let w = world().await;
    w.connect_publisher().await;
    w.fake.lock().unwrap().on_post = OnPost::Refuse;
    let id = draft(&w, "v0.2.0", json!({})).await;

    let release = w.publish(&id).await.unwrap();
    assert_eq!(w.posts().len(), 1);
    assert_eq!(release["status"], "DRAFT");
    assert_eq!(
        release["publishError"],
        "GitHub refused to publish v0.2.0: Validation Failed: tag_name is not a valid tag"
    );
    assert_eq!(release["publishUnanswered"], false);
    let edited = w.update(&id, json!({ "name": "Spring" })).await.unwrap();
    assert_eq!(edited["name"], "Spring");
}

#[tokio::test]
async fn a_server_error_or_a_broken_answer_leaves_an_unanswered_locked_draft() {
    for on_post in [OnPost::Fail, OnPost::Cut] {
        let w = world().await;
        w.connect_publisher().await;
        w.fake.lock().unwrap().on_post = on_post;
        let id = draft(&w, "v0.2.0", json!({})).await;

        let release = w.publish(&id).await.unwrap();
        assert_eq!(w.posts().len(), 1, "{on_post:?}");
        assert_eq!(release["status"], "DRAFT", "{on_post:?}");
        assert_eq!(release["publishUnanswered"], true, "{on_post:?}");
        assert_eq!(release["publishError"], unanswered_error("v0.2.0"));
        assert_eq!(
            w.update(&id, json!({ "name": "Spring" }))
                .await
                .unwrap_err(),
            UNANSWERED,
            "{on_post:?}"
        );
        assert_eq!(w.delete(&id).await.unwrap_err(), UNANSWERED, "{on_post:?}");
    }
}

fn github_error(status: Option<u16>, message: &str, limited: bool) -> anyhow::Error {
    anyhow!(GithubError {
        status,
        message: message.to_string(),
        rate_limited_until: limited.then(Utc::now),
    })
}

#[test]
fn answer_of_tells_a_page_from_a_refusal_from_no_answer() {
    let unreachable = github_error(
        None,
        "GitHub could not be reached (POST /repos/acme/app/releases): connection reset",
        false,
    );
    assert_eq!(answer_of("v0.2.0", Err(unreachable)), Answer::Unanswered);
    let unavailable = github_error(
        Some(503),
        "GitHub refused POST /repos/acme/app/releases (503 Service Unavailable): down",
        false,
    );
    assert_eq!(answer_of("v0.2.0", Err(unavailable)), Answer::Unanswered);
    assert_eq!(
        answer_of("v0.2.0", Ok(json!({ "id": 5 }))),
        Answer::Unanswered,
        "a 2xx without html_url is no answer"
    );
    let page = json!({ "id": 5, "html_url": url("v0.2.0") });
    assert_eq!(answer_of("v0.2.0", Ok(page.clone())), Answer::Made(page));

    let invalid = github_error(Some(422), "GitHub refused POST /repos/acme/app/releases (422 Unprocessable Entity): Validation Failed", false);
    assert_eq!(
        answer_of("v0.2.0", Err(invalid)),
        Answer::Refused("GitHub refused to publish v0.2.0: Validation Failed".into())
    );
    let hint = " The GitHub connection needs Contents write, and Workflows write when the commit changes a workflow file.";
    let forbidden = "GitHub refused POST /repos/acme/app/releases (403 Forbidden): Resource not accessible by integration";
    assert_eq!(
        answer_of("v0.2.0", Err(github_error(Some(403), forbidden, false))),
        Answer::Refused(format!(
            "GitHub refused to publish v0.2.0: Resource not accessible by integration{hint}"
        ))
    );
    let limited =
        "GitHub refused POST /repos/acme/app/releases (403 Forbidden): API rate limit exceeded";
    assert_eq!(
        answer_of("v0.2.0", Err(github_error(Some(403), limited, true))),
        Answer::Refused("GitHub refused to publish v0.2.0: API rate limit exceeded".into()),
        "a rate limit gets no hint"
    );
}

#[tokio::test]
async fn publishing_a_published_release_asks_github_nothing() {
    let w = world().await;
    w.connect_publisher().await;
    let id = draft(&w, "v0.2.0", json!({})).await;
    let published = w.publish(&id).await.unwrap();
    w.fake.lock().unwrap().seen.clear();

    assert_eq!(w.publish(&id).await.unwrap(), published);
    assert!(w.fake.lock().unwrap().seen.is_empty());
    assert_eq!(w.posts().len(), 1);
}

#[tokio::test]
async fn two_publishes_at_once_make_one_post() {
    let w = world().await;
    w.connect_publisher().await;
    let id = draft(&w, "v0.2.0", json!({})).await;

    let (first, second) = tokio::join!(w.publish(&id), w.publish(&id));
    assert_eq!(w.posts().len(), 1);
    assert_eq!(first.unwrap()["status"], "PUBLISHED");
    assert_eq!(second.unwrap()["status"], "PUBLISHED");
}

#[tokio::test]
async fn a_stranger_and_an_unknown_id_find_no_such_release() {
    let w = world().await;
    w.connect_publisher().await;
    let id = draft(&w, "v0.2.0", json!({})).await;
    let stranger = w.stranger().await;

    assert_eq!(
        w.publish_as(stranger, &id).await.unwrap_err(),
        "no such release"
    );
    assert_eq!(
        w.publish(&json!(Uuid::now_v7())).await.unwrap_err(),
        "no such release"
    );
    assert_eq!(
        w.publish(&json!("not-a-uuid")).await.unwrap_err(),
        "no such release"
    );
    assert!(w.posts().is_empty());
    assert_eq!(w.read(&id).await["status"], "DRAFT");
}

#[tokio::test]
async fn a_published_release_keeps_its_tasks_once_its_own_tag_is_fetched() {
    let w = world().await;
    w.connect_publisher().await;
    let id = draft(&w, "v0.2.0", json!({})).await;
    w.publish(&id).await.unwrap();

    let tags = [("v0.1.0", 3), ("nightly", 5), ("v0.2.0", 8)].map(|(name, at)| RecordedTag {
        name: name.into(),
        revision: commit(at),
        tagged_at: None,
    });
    let line: Vec<String> = (1..=8).map(commit).collect();
    ReleaseHistoryService::new(&w.engine.db)
        .record(w.app, 1, &line, &tags)
        .await
        .unwrap();

    assert_eq!(keys(&w.read(&id).await), ["BAL-2", "BAL-3"]);
    let query = format!(
        r#"{{ repo(id: "{}") {{ releasePreview(commit: "{}") {{ previousTag tasks {{ issue {{ key }} }} }} }} }}"#,
        w.app,
        commit(8)
    );
    let preview = w.gql(&query, json!({})).await.unwrap()["repo"]["releasePreview"].clone();
    assert_eq!(preview["previousTag"], "v0.2.0");
    assert_eq!(preview["tasks"], json!([]));
}

#[tokio::test]
async fn unedited_notes_of_unknown_tasks_are_not_published_and_written_ones_are() {
    let w = world().await;
    w.connect_publisher().await;
    w.move_main(commit(9));
    let id = draft(&w, "v0.2.0", json!({})).await;
    let fetches = w.fetches(w.app).await;

    let release = w.publish(&id).await.unwrap();
    assert_eq!(release["status"], "DRAFT");
    assert_eq!(
        release["publishError"],
        "The tasks of v0.2.0 are not known yet, so its notes cannot be worked out. Publish again after the next fetch, or write the notes."
    );
    assert_eq!(release["publishUnanswered"], false);
    assert!(w.posts().is_empty());
    assert!(w.fake.lock().unwrap().token_requests.is_empty());
    assert_eq!(w.fetches(w.app).await, fetches + 1, "a fetch is queued");

    w.update(&id, json!({ "notes": "Hand written." }))
        .await
        .unwrap();
    let published = w.publish(&id).await.unwrap();
    assert_eq!(published["status"], "PUBLISHED");
    assert_eq!(w.posts()[0]["body"], "Hand written.");
    assert_eq!(w.posts()[0]["target_commitish"], commit(9));
}
