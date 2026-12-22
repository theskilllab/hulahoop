use super::*;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
    Json, Router,
};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

/// Records every `access_tokens` body and refuses writes a token's scope
/// does not allow, the way GitHub does.
#[derive(Default)]
struct Mint {
    bodies: Mutex<Vec<serde_json::Value>>,
}

async fn installation() -> Json<serde_json::Value> {
    Json(serde_json::json!({"id": 7}))
}

async fn mint(
    State(mint): State<Arc<Mint>>,
    Path(_id): Path<i64>,
    body: Option<Json<serde_json::Value>>,
) -> Json<serde_json::Value> {
    let body = body.map(|b| b.0).unwrap_or(serde_json::Value::Null);
    let mut bodies = mint.bodies.lock().unwrap();
    bodies.push(body);
    Json(serde_json::json!({"token": format!("tok-{}", bodies.len() - 1)}))
}

async fn write_contents(
    State(mint): State<Arc<Mint>>,
    Path((_owner, repo, _path)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> StatusCode {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let Some(index) = auth
        .strip_prefix("Bearer tok-")
        .or_else(|| auth.strip_prefix("token tok-"))
        .and_then(|n| n.parse::<usize>().ok())
    else {
        return StatusCode::UNAUTHORIZED;
    };
    let bodies = mint.bodies.lock().unwrap();
    let scope = &bodies[index];
    let repos = scope["repositories"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !repos.iter().any(|r| r == repo.as_str()) {
        return StatusCode::NOT_FOUND;
    }
    if scope["permissions"]["contents"] != "write" {
        return StatusCode::FORBIDDEN;
    }
    StatusCode::OK
}

async fn serve_fake() -> (String, Arc<Mint>) {
    let mint_state = Arc::new(Mint::default());
    let app = Router::new()
        .route("/repos/{owner}/{repo}/installation", get(installation))
        .route("/app/installations/{id}/access_tokens", post(mint))
        .route("/repos/{owner}/{repo}/contents/{path}", put(write_contents))
        .with_state(mint_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, mint_state)
}

fn read_scope() -> TokenScope {
    TokenScope {
        permissions: serde_json::json!({
            "contents": "read", "metadata": "read", "pull_requests": "read"
        }),
    }
}

fn write_scope() -> TokenScope {
    TokenScope {
        permissions: serde_json::json!({"contents": "write", "metadata": "read"}),
    }
}

#[tokio::test]
async fn a_run_token_is_requested_for_one_repository_with_three_read_permissions() {
    let (base, mint) = serve_fake().await;
    installation_token_at(
        &reqwest::Client::new(),
        &base,
        "jwt",
        "acme",
        "widgets",
        &read_scope(),
    )
    .await
    .unwrap();
    let bodies = mint.bodies.lock().unwrap();
    assert_eq!(
        bodies[0],
        serde_json::json!({
            "repositories": ["widgets"],
            "permissions": {"contents": "read", "metadata": "read", "pull_requests": "read"}
        })
    );
}

#[tokio::test]
async fn a_clone_token_is_requested_for_one_repository_with_contents_write() {
    let (base, mint) = serve_fake().await;
    installation_token_at(
        &reqwest::Client::new(),
        &base,
        "jwt",
        "acme",
        "widgets",
        &write_scope(),
    )
    .await
    .unwrap();
    let bodies = mint.bodies.lock().unwrap();
    assert_eq!(
        bodies[0],
        serde_json::json!({
            "repositories": ["widgets"],
            "permissions": {"contents": "write", "metadata": "read"}
        })
    );
}

#[tokio::test]
async fn a_token_minted_for_the_task_repo_cannot_write_to_another_repo() {
    let (base, _mint) = serve_fake().await;
    let http = reqwest::Client::new();
    let token = installation_token_at(&http, &base, "jwt", "acme", "widgets", &write_scope())
        .await
        .unwrap();
    let push = |repo: &'static str| {
        http.put(format!("{base}/repos/acme/{repo}/contents/f"))
            .bearer_auth(&token)
            .send()
    };
    assert!(push("widgets").await.unwrap().status().is_success());
    assert!(!push("other").await.unwrap().status().is_success());
}

#[tokio::test]
async fn a_run_token_cannot_push_even_to_the_task_repo() {
    let (base, _mint) = serve_fake().await;
    let http = reqwest::Client::new();
    let token = installation_token_at(&http, &base, "jwt", "acme", "widgets", &read_scope())
        .await
        .unwrap();
    let status = http
        .put(format!("{base}/repos/acme/widgets/contents/f"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .status();
    assert!(
        !status.is_success(),
        "a read-only run token pushed: {status}"
    );
}
