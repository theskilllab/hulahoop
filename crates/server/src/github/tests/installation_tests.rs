use super::*;
use axum::http::StatusCode;
use axum::{extract::State, http::HeaderMap, routing::get, Json, Router};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

/// What the fake answers on `/app/installations`, and the authorization
/// headers it was asked with.
struct Listing {
    status: u16,
    body: serde_json::Value,
    auth: Mutex<Vec<String>>,
}

async fn installations(
    State(listing): State<Arc<Listing>>,
    headers: HeaderMap,
) -> (StatusCode, Json<serde_json::Value>) {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    listing.auth.lock().unwrap().push(auth);
    (
        StatusCode::from_u16(listing.status).unwrap(),
        Json(listing.body.clone()),
    )
}

async fn serve_fake(status: u16, body: serde_json::Value) -> (String, Arc<Listing>) {
    let listing = Arc::new(Listing {
        status,
        body,
        auth: Mutex::new(Vec::new()),
    });
    let app = Router::new()
        .route("/app/installations", get(installations))
        .with_state(listing.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, listing)
}

fn two_installations() -> serde_json::Value {
    serde_json::json!([
        {
            "id": 101,
            "account": {"login": "acme", "type": "Organization"},
            "repository_selection": "all",
            "suspended_at": null,
            "permissions": {
                "contents": "write", "pull_requests": "write", "workflows": "write",
                "checks": "read", "security_events": "read", "statuses": "read",
                "issues": "read", "actions": "read", "metadata": "read"
            }
        },
        {
            "id": 202,
            "account": {"login": "rezmuh", "type": "User"},
            "repository_selection": "selected",
            "suspended_at": "2026-11-01T00:00:00Z",
            "permissions": {"contents": "write", "pull_requests": "write", "metadata": "read"}
        }
    ])
}

#[tokio::test]
async fn the_installations_are_read_with_their_grants_and_repository_selection() {
    let (base, listing) = serve_fake(200, two_installations()).await;
    let found = installations_at(&reqwest::Client::new(), &base, "the-jwt")
        .await
        .unwrap();
    assert_eq!(found.len(), 2);

    let acme = found.iter().find(|i| i.account == "acme").unwrap();
    assert_eq!(acme.id, "101");
    assert_eq!(acme.account_type, "Organization");
    assert!(acme.all_repositories);
    assert!(!acme.suspended);
    assert_eq!(acme.permissions.len(), NEEDED.len());
    assert!(
        acme.permissions.iter().all(|p| p.ok),
        "{:?}",
        acme.permissions
    );

    let mine = found.iter().find(|i| i.account == "rezmuh").unwrap();
    assert_eq!(mine.id, "202");
    assert_eq!(mine.account_type, "User");
    assert!(!mine.all_repositories);
    assert!(mine.suspended);
    let workflows = mine
        .permissions
        .iter()
        .find(|p| p.key == "workflows")
        .unwrap();
    assert!(!workflows.ok);
    assert_eq!(workflows.granted, None);

    let auth = listing.auth.lock().unwrap();
    assert!(
        auth.iter().all(|a| a == "Bearer the-jwt"),
        "the listing was not signed with the app's JWT: {auth:?}"
    );
    assert!(!auth.is_empty());
}

#[test]
fn a_needed_permission_is_granted_missing_or_too_weak() {
    let checked = check_permissions(&serde_json::json!({
        "contents": "write", "pull_requests": "read", "checks": "read"
    }));
    let keys: Vec<&str> = checked.iter().map(|p| p.key.as_str()).collect();
    let table: Vec<&str> = NEEDED.iter().map(|n| n.key).collect();
    assert_eq!(keys, table, "one entry per NEEDED row, in table order");

    let get = |key: &str| checked.iter().find(|p| p.key == key).unwrap();
    let contents = get("contents");
    assert!(contents.ok);
    assert_eq!(contents.granted.as_deref(), Some("write"));
    assert_eq!(contents.needed, "write");

    let pulls = get("pull_requests");
    assert!(!pulls.ok);
    assert_eq!(pulls.granted.as_deref(), Some("read"));
    assert_eq!(pulls.needed, "write");

    let workflows = get("workflows");
    assert!(!workflows.ok);
    assert_eq!(workflows.granted, None);
    assert_eq!(workflows.name, "Workflows");
    assert!(!workflows.serves.is_empty());

    let checks = get("checks");
    assert!(checks.ok);
    assert_eq!(checks.granted.as_deref(), Some("read"));

    let scanning = get("security_events");
    assert_eq!(scanning.name, "Code scanning alerts");
    assert!(!scanning.ok);
}

#[test]
fn a_stronger_grant_than_needed_is_enough() {
    let checked = check_permissions(&serde_json::json!({
        "checks": "write", "actions": "admin"
    }));
    assert!(checked.iter().find(|p| p.key == "checks").unwrap().ok);
    assert!(checked.iter().find(|p| p.key == "actions").unwrap().ok);
}

#[tokio::test]
async fn a_refused_listing_is_an_error_with_githubs_reason() {
    let (base, _listing) = serve_fake(
        401,
        serde_json::json!({"message": "A JSON web token could not be decoded"}),
    )
    .await;
    let error = installations_at(&reqwest::Client::new(), &base, "bad-jwt")
        .await
        .unwrap_err();
    let text = format!("{error:#}");
    assert!(
        text.contains("A JSON web token could not be decoded"),
        "{text}"
    );
}

#[test]
fn every_permission_the_agent_token_asks_for_is_needed() {
    for name in AGENT_PERMISSIONS.iter().filter(|n| **n != "metadata") {
        assert!(
            NEEDED.iter().any(|n| n.key == *name),
            "the agent token asks for `{name}`, which NEEDED does not list"
        );
    }
    for key in [
        "contents",
        "pull_requests",
        "workflows",
        "checks",
        "security_events",
    ] {
        assert!(NEEDED.iter().any(|n| n.key == key), "`{key}` is not needed");
    }
    assert_eq!(
        NEEDED.iter().find(|n| n.key == "workflows").unwrap().level,
        "write"
    );
}

#[test]
fn a_workflows_push_refusal_names_the_permission() {
    let error = "git could not push hulahoop/HUL-43: To github.com:rezmuh/hulahoop.git\n \
            ! [remote rejected] hulahoop/HUL-43 -> hulahoop/HUL-43 (refusing to allow a \
            GitHub App to create or update workflow `.github/workflows/ci.yml` without \
            `workflows` permission)\nerror: failed to push some refs";
    assert_eq!(missing_permission(error).map(|n| n.key), Some("workflows"));
}

#[test]
fn a_refused_api_call_names_the_permission_its_call_needs() {
    let pull =
        "github refused the pull request (403 Forbidden): Resource not accessible by integration";
    assert_eq!(
        missing_permission(pull).map(|n| n.key),
        Some("pull_requests")
    );
    let review =
        "github refused the review (403 Forbidden): Resource not accessible by integration";
    assert_eq!(
        missing_permission(review).map(|n| n.key),
        Some("pull_requests")
    );
    let reviews =
        "github refused the reviews (403 Forbidden): Resource not accessible by integration";
    assert_eq!(
        missing_permission(reviews).map(|n| n.key),
        Some("pull_requests")
    );
    let verdict = "github refused the verdict comment (403 Forbidden): Resource not accessible by integration";
    assert_eq!(
        missing_permission(verdict).map(|n| n.key),
        Some("pull_requests")
    );
    let checks =
        "github refused the check runs (403 Forbidden): Resource not accessible by integration";
    assert_eq!(missing_permission(checks).map(|n| n.key), Some("checks"));
    let push = "git could not push hulahoop/HUL-7: remote: Permission to rezmuh/hulahoop.git \
            denied to hulahoop[bot].\nfatal: unable to access 'https://github.com/rezmuh/hulahoop.git/': \
            The requested URL returned error: 403";
    assert_eq!(missing_permission(push).map(|n| n.key), Some("contents"));
}

#[test]
fn an_ordinary_failure_names_no_permission() {
    assert!(missing_permission("main could not move forward").is_none());
    assert!(missing_permission("the checks did not finish within 60 minutes").is_none());
    assert!(missing_permission(
        "refusing to allow a GitHub App to do it without `made_up` permission"
    )
    .is_none());
    assert!(missing_permission("Resource not accessible by integration").is_none());
}
