//! Publishing again after a try that got no answer: the page GitHub made is
//! adopted rather than made twice, a tag that is someone else's is left
//! alone, and a failure before the `POST` keeps the answer owed.

use super::{commit, world, OnPost, World};
use crate::db::now_rfc3339;
use serde_json::{json, Value};

/// A saved draft `v0.2.0` of `app` at c8, with Contents write; its id.
async fn draft(w: &World) -> Value {
    w.connect_publisher().await;
    w.create(w.new_release("v0.2.0", json!({}))).await.unwrap()["id"].clone()
}

/// The draft as an earlier try left it: asked, no answer.
async fn owed(w: &World, id: &Value) {
    w.set_column(id, "publish_started_at", Some(&now_rfc3339()))
        .await;
}

fn put_tag(w: &World, at: String) {
    w.fake.lock().unwrap().tags.insert("v0.2.0".into(), at);
}

#[tokio::test]
async fn a_page_made_without_an_answer_is_adopted_on_the_next_press() {
    let w = world().await;
    let id = draft(&w).await;
    w.fake.lock().unwrap().on_post = OnPost::MakeThenFail;
    let first = w.publish(&id).await.unwrap();
    assert_eq!(first["status"], "DRAFT");
    assert_eq!(first["publishUnanswered"], true);

    w.fake.lock().unwrap().on_post = OnPost::Make;
    let second = w.publish(&id).await.unwrap();
    assert_eq!(w.posts().len(), 1, "no second POST");
    assert_eq!(second["status"], "PUBLISHED");
    assert_eq!(
        second["githubUrl"],
        "https://github.test/acme/app/releases/tag/v0.2.0"
    );
    assert_eq!(second["publishUnanswered"], false);
    assert_eq!(second["publishError"], Value::Null);
}

#[tokio::test]
async fn a_tag_at_the_commit_without_a_page_gets_the_page_and_no_second_tag() {
    let w = world().await;
    let id = draft(&w).await;
    owed(&w, &id).await;
    put_tag(&w, commit(8));

    let release = w.publish(&id).await.unwrap();
    assert_eq!(w.posts().len(), 1);
    assert_eq!(release["status"], "PUBLISHED");
    let fake = w.fake.lock().unwrap();
    assert_eq!(fake.tags.len(), 1);
    assert_eq!(fake.tags["v0.2.0"], commit(8));
}

#[tokio::test]
async fn a_tag_on_another_commit_is_someone_elses() {
    let w = world().await;
    let id = draft(&w).await;
    owed(&w, &id).await;
    put_tag(&w, commit(7));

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
async fn a_failure_before_the_post_keeps_the_answer_owed() {
    let w = world().await;
    let id = draft(&w).await;
    owed(&w, &id).await;
    w.fake.lock().unwrap().installation_down = true;

    let release = w.publish(&id).await.unwrap();
    assert!(w.posts().is_empty());
    assert_eq!(release["status"], "DRAFT");
    let error = release["publishError"].as_str().unwrap();
    assert!(
        error.starts_with("GitHub could not be asked before publishing v0.2.0: "),
        "{error}"
    );
    assert_eq!(release["publishUnanswered"], true);
}

#[tokio::test]
async fn an_adopted_page_without_a_url_is_no_answer() {
    let w = world().await;
    let id = draft(&w).await;
    owed(&w, &id).await;
    put_tag(&w, commit(8));
    w.fake
        .lock()
        .unwrap()
        .pages
        .insert("v0.2.0".into(), json!({ "id": 1000, "tag_name": "v0.2.0" }));

    let release = w.publish(&id).await.unwrap();
    assert!(w.posts().is_empty());
    assert_eq!(release["status"], "DRAFT");
    assert_eq!(release["publishUnanswered"], true);
    assert_eq!(
        release["publishError"],
        "GitHub did not answer, so it is not known whether v0.2.0 was made. Publish again to check."
    );
}
