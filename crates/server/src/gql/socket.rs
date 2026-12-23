//! The GraphQL WebSocket: the transport subscriptions arrive on, and its close codes.

use super::HulahoopSchema;
use crate::auth;
use async_graphql::http::{WebSocket, WebSocketProtocols, WsMessage, ALL_WEBSOCKET_PROTOCOLS};
use axum::extract::WebSocketUpgrade;
use axum::http::header::SEC_WEBSOCKET_PROTOCOL;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use futures::{future, stream};
use std::sync::Arc;
use std::time::Duration;
use tokio::time;
use tokio::time::Instant;

/// What a WebSocket whose `connection_init` carried the wrong token is told.
pub const BAD_TOKEN: &str = "bad token";
/// `graphql-transport-ws`'s "Forbidden": the token did not match, and trying
/// again with the same one will not change that.
pub const CLOSE_FORBIDDEN: u16 = 4403;
/// `graphql-transport-ws`'s "Connection initialisation timeout".
pub const CLOSE_INIT_TIMEOUT: u16 = 4408;
/// How long a socket may stay open without a successful `connection_init`.
pub const WS_INIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The GraphQL WebSocket, which carries subscriptions. Speaks both
/// `graphql-transport-ws` and the older `graphql-ws`. The client proves it holds
/// a server, session or API token in `connection_init` (`{ "token": "…" }`); without it the
/// connection closes before any subscription starts: 4403 for a wrong token,
/// 4408 when no `connection_init` was accepted within [`WS_INIT_TIMEOUT`], and
/// 1011 for a subscription sent before it.
pub async fn serve_websocket(
    schema: HulahoopSchema,
    auth: Arc<auth::Authenticator>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    use axum::response::IntoResponse;
    use futures::{SinkExt, StreamExt};
    let protocol = headers
        .get(SEC_WEBSOCKET_PROTOCOL)
        .and_then(|value| value.to_str().ok())
        .and_then(|protocols| {
            protocols
                .split(',')
                .find_map(|p| p.trim().parse::<WebSocketProtocols>().ok())
        });
    let Some(protocol) = protocol else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    upgrade
        .protocols(ALL_WEBSOCKET_PROTOCOLS)
        .on_upgrade(move |socket| async move {
            use axum::extract::ws::{CloseFrame, Message};
            let (mut sink, stream) = socket.split();
            let input = stream
                .take_while(|message| future::ready(message.is_ok()))
                .filter_map(|message| {
                    future::ready(match message {
                        Ok(message @ (Message::Text(_) | Message::Binary(_))) => {
                            Some(message.into_data())
                        }
                        _ => None,
                    })
                });
            let output = socket_messages(schema, auth, input, protocol, WS_INIT_TIMEOUT);
            futures::pin_mut!(output);
            while let Some(message) = output.next().await {
                let message = match message {
                    WsMessage::Text(text) => Message::Text(text.into()),
                    WsMessage::Close(code, reason) => Message::Close(Some(CloseFrame {
                        code,
                        reason: reason.into(),
                    })),
                };
                if sink.send(message).await.is_err() {
                    break;
                }
            }
        })
}

/// The protocol side of [`serve_websocket`], over any stream of client frames,
/// so it can be driven without a socket. `init_timeout` is how long the client
/// has to get a `connection_init` accepted.
pub fn socket_messages<S>(
    schema: HulahoopSchema,
    auth: Arc<auth::Authenticator>,
    input: S,
    protocol: WebSocketProtocols,
    init_timeout: Duration,
) -> impl futures::Stream<Item = WsMessage> + Send + 'static
where
    S: futures::Stream + Send + Unpin + 'static,
    S::Item: AsRef<[u8]>,
{
    use async_graphql::http::WsMessage;
    use futures::StreamExt;
    let inner = WebSocket::new(schema, input, protocol)
        .on_connection_init(move |payload: serde_json::Value| async move {
            let provided = payload["token"].as_str().unwrap_or_default().to_string();
            match auth.resolve(&provided).await {
                Ok(Some(user)) => {
                    let mut data = async_graphql::Data::default();
                    data.insert(user);
                    Ok(data)
                }
                _ => Err(async_graphql::Error::new(BAD_TOKEN)),
            }
        })
        .boxed();
    let deadline = Some(Instant::now() + init_timeout);
    stream::unfold(
        (inner, deadline, false),
        |(mut inner, mut deadline, done)| async move {
            if done {
                return None;
            }
            let message = match deadline {
                Some(at) => tokio::select! {
                    message = inner.next() => message?,
                    _ = time::sleep_until(at) => {
                        let close = WsMessage::Close(
                            CLOSE_INIT_TIMEOUT,
                            "Connection initialisation timeout".to_string(),
                        );
                        return Some((close, (inner, None, true)));
                    }
                },
                None => inner.next().await?,
            };
            let message = match message {
                WsMessage::Text(text) => {
                    let acked = serde_json::from_str::<serde_json::Value>(&text)
                        .is_ok_and(|value| value["type"] == "connection_ack");
                    if acked {
                        deadline = None;
                    }
                    WsMessage::Text(text)
                }
                // async-graphql closes a refused init with 1002; the client is
                // told the protocol's own "forbidden" instead.
                WsMessage::Close(1002, reason) if reason == BAD_TOKEN => {
                    WsMessage::Close(CLOSE_FORBIDDEN, reason)
                }
                other => other,
            };
            let closing = matches!(message, WsMessage::Close(..));
            Some((message, (inner, deadline, closing)))
        },
    )
}
