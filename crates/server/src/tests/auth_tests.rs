//! Both ways into GraphQL — HTTP and the WebSocket — want the server token.

use super::*;
use async_graphql::http::{WebSocketProtocols, WsMessage};
use futures::stream;
use futures::StreamExt;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;
use std::{env, fs};
use tokio::net::TcpListener;
use tokio::time;

const TOKEN: &str = "the-server-token";

async fn engine() -> (Arc<engine::Engine>, PathBuf) {
    let directory = env::temp_dir().join(format!("hulahoop-auth-{}", uuid::Uuid::now_v7()));
    let database = db::Db::open(&directory).await.unwrap();
    database.seed_local().await.unwrap();
    (Arc::new(engine::Engine::new(database)), directory)
}

#[tokio::test]
async fn graphql_over_http_needs_the_token() {
    let (engine, directory) = engine().await;
    let app = router(Arc::new(api::ApiState {
        engine,
        token: TOKEN.to_string(),
        runner_id_default: "runner-test".to_string(),
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let http = reqwest::Client::new();
    let url = format!("http://{address}/graphql");
    let query = json!({ "query": "{ workspaces { id } }" });

    let none = http.post(&url).json(&query).send().await.unwrap();
    assert_eq!(none.status(), reqwest::StatusCode::UNAUTHORIZED);
    let wrong = http
        .post(&url)
        .bearer_auth("not-the-token")
        .json(&query)
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), reqwest::StatusCode::UNAUTHORIZED);
    // A cross-site "simple request" gets nowhere either.
    let simple = http
        .post(&url)
        .header("content-type", "text/plain")
        .body(query.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(simple.status(), reqwest::StatusCode::UNAUTHORIZED);

    let right = http
        .post(&url)
        .bearer_auth(TOKEN)
        .json(&query)
        .send()
        .await
        .unwrap();
    assert_eq!(right.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = right.json().await.unwrap();
    assert!(body.get("errors").is_none(), "{body}");
    assert!(body["data"]["workspaces"].is_array(), "{body}");

    // Health stays open, so a launcher can wait for the server.
    let health = http
        .get(format!("http://{address}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), reqwest::StatusCode::OK);
    let _ = fs::remove_dir_all(&directory);
}

/// The frames a socket answers to `input`, until it closes or goes quiet.
async fn answers(input: Vec<serde_json::Value>, init_timeout: Duration) -> Vec<WsMessage> {
    let (engine, directory) = engine().await;
    let schema = gql::build_schema(engine.clone());
    let frames: Vec<String> = input.iter().map(|frame| frame.to_string()).collect();
    // The client keeps the socket open after its frames, as a real one would.
    let input = stream::iter(frames).chain(stream::pending()).boxed();
    let output = gql::socket_messages(
        schema,
        Arc::new(auth::Authenticator::new(engine, TOKEN.to_string())),
        input,
        WebSocketProtocols::GraphQLWS,
        init_timeout,
    );
    futures::pin_mut!(output);
    let mut seen = Vec::new();
    while let Ok(Some(message)) = time::timeout(Duration::from_secs(1), output.next()).await {
        seen.push(message);
    }
    let _ = fs::remove_dir_all(&directory);
    seen
}

fn closed_with(messages: &[WsMessage]) -> Option<(u16, String)> {
    messages.iter().find_map(|message| match message {
        WsMessage::Close(code, reason) => Some((*code, reason.clone())),
        WsMessage::Text(_) => None,
    })
}

#[tokio::test]
async fn a_socket_with_the_wrong_token_is_closed_as_forbidden() {
    let seen = answers(
        vec![json!({ "type": "connection_init", "payload": { "token": "nope" } })],
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(
        closed_with(&seen),
        Some((gql::CLOSE_FORBIDDEN, gql::BAD_TOKEN.to_string()))
    );
}

#[tokio::test]
async fn a_subscription_before_connection_init_closes_the_socket() {
    let seen = answers(
            vec![json!({
                "type": "subscribe", "id": "1",
                "payload": { "query": "subscription { runDiff(runId: \"00000000-0000-0000-0000-000000000000\") { patch } }" }
            })],
            Duration::from_secs(10),
        )
        .await;
    let (code, _) = closed_with(&seen).expect("the socket is closed");
    assert_eq!(code, 1011);
    assert!(
        seen.iter()
            .all(|m| !matches!(m, WsMessage::Text(text) if text.contains("\"next\""))),
        "{seen:?}"
    );
}

#[tokio::test]
async fn a_socket_that_never_initialises_is_closed() {
    let seen = answers(Vec::new(), Duration::from_millis(100)).await;
    assert_eq!(
        closed_with(&seen).map(|(code, _)| code),
        Some(gql::CLOSE_INIT_TIMEOUT)
    );
}

#[tokio::test]
async fn the_right_token_is_acknowledged_and_the_timeout_stops() {
    let seen = answers(
        vec![json!({ "type": "connection_init", "payload": { "token": TOKEN } })],
        Duration::from_millis(200),
    )
    .await;
    assert!(
        matches!(&seen[0], WsMessage::Text(text) if text.contains("connection_ack")),
        "{seen:?}"
    );
    assert_eq!(closed_with(&seen), None, "an initialised socket stays open");
}
