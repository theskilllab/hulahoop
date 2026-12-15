//! What the fake GitHub does for publishing: it mints an installation token,
//! creates a release page (and its tag) the way `on_post` says, and answers
//! the reads of a tag and of the page on a tag.

use super::Fake;
use axum::body::{Body, Bytes};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::stream;
use serde_json::{json, Value};
use std::io;

/// What the fake does with a `POST …/releases`.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) enum OnPost {
    /// Store the tag and the page, and answer 201 with the page.
    #[default]
    Make,
    /// 422 with GitHub's reason; nothing stored.
    Refuse,
    /// 500; nothing stored.
    Fail,
    /// Store the tag and the page, then answer 502: the answer is lost.
    MakeThenFail,
    /// Nothing stored; a 201 whose body breaks off, which stands for a
    /// GitHub that does not answer.
    Cut,
}

/// Every request but a GET. Only the token and the release routes write;
/// anything else is refused as before.
pub(super) fn post(fake: &mut Fake, parts: &[&str], body: &Bytes) -> Response {
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match parts {
        ["app", "installations", "77", "access_tokens"] => {
            fake.token_requests.push(body);
            (StatusCode::CREATED, Json(json!({ "token": "ghs_publish" }))).into_response()
        }
        ["repos", _, _, "releases"] => {
            fake.posts.push(body.clone());
            create(fake, &body)
        }
        _ => (
            StatusCode::METHOD_NOT_ALLOWED,
            Json(json!({ "message": "read only" })),
        )
            .into_response(),
    }
}

fn create(fake: &mut Fake, body: &Value) -> Response {
    let tag = body["tag_name"].as_str().unwrap_or_default().to_string();
    let commit = body["target_commitish"].as_str().unwrap_or_default();
    match fake.on_post {
        OnPost::Make => (StatusCode::CREATED, Json(make(fake, &tag, commit))).into_response(),
        OnPost::MakeThenFail => {
            make(fake, &tag, commit);
            refusal(StatusCode::BAD_GATEWAY, json!({ "message": "Bad Gateway" }))
        }
        OnPost::Refuse => refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({
                "message": "Validation Failed",
                "errors": [{ "message": "tag_name is not a valid tag" }],
            }),
        ),
        OnPost::Fail => refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "message": "Server Error" }),
        ),
        OnPost::Cut => {
            let cut = stream::once(async { Err::<Bytes, io::Error>(io::Error::other("cut")) });
            Response::builder()
                .status(StatusCode::CREATED)
                .body(Body::from_stream(cut))
                .unwrap()
        }
    }
}

/// Stores a page on `tag`, and the tag at `commit` unless it is there
/// already: GitHub puts a page on an existing tag and makes no second one.
pub(crate) fn make(fake: &mut Fake, tag: &str, commit: &str) -> Value {
    fake.tags
        .entry(tag.to_string())
        .or_insert_with(|| commit.to_string());
    let page = json!({
        "id": 1000 + fake.pages.len(),
        "html_url": format!("https://github.test/acme/app/releases/tag/{tag}"),
        "tag_name": tag,
    });
    fake.pages.insert(tag.to_string(), page.clone());
    page
}

/// `GET …/git/ref/tags/{tag}`, always a plain tag.
pub(super) fn tag_ref(fake: &Fake, tag: &str) -> Response {
    match fake.tags.get(tag) {
        Some(commit) => Json(json!({
            "ref": format!("refs/tags/{tag}"),
            "object": { "type": "commit", "sha": commit },
        }))
        .into_response(),
        None => not_found(),
    }
}

/// `GET …/releases/tags/{tag}`.
pub(super) fn page(fake: &Fake, tag: &str) -> Response {
    match fake.pages.get(tag) {
        Some(page) => Json(page.clone()).into_response(),
        None => not_found(),
    }
}

fn refusal(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

fn not_found() -> Response {
    refusal(StatusCode::NOT_FOUND, json!({ "message": "Not Found" }))
}
