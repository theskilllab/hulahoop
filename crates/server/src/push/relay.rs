//! The relay's two calls, as its README's "The contract" gives them. Each
//! answer is reduced to what the sender acts on; no call returns an error.

use super::message::Message;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::json;

/// What `POST /v1/register` answered.
pub(super) enum Registered {
    Key(String),
    LimitReached { lifts_at: Option<String> },
    Failed,
}

/// What `POST /v1/send` answered.
pub(super) enum Answer {
    Sent { results: Vec<Delivery> },
    UnknownKey,
    LimitReached { lifts_at: Option<String> },
    Unavailable,
    Refused,
    Failed,
}

/// One device's result in a `200`; `device` is its index in the send.
#[derive(Deserialize)]
pub(super) struct Delivery {
    pub(super) device: usize,
    pub(super) status: String,
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

#[derive(Deserialize)]
struct Limit {
    lifts_at: Option<String>,
}

#[derive(Deserialize)]
struct Results {
    results: Vec<Delivery>,
}

/// Registers a new installation and returns its key.
pub(super) async fn register(client: &Client, base: &str) -> Registered {
    let request = client.post(format!("{base}/v1/register")).json(&json!({}));
    let Ok(response) = request.send().await else {
        return Registered::Failed;
    };
    match response.status() {
        StatusCode::CREATED => match response.json::<Key>().await {
            Ok(body) => Registered::Key(body.key),
            Err(_) => Registered::Failed,
        },
        StatusCode::TOO_MANY_REQUESTS => Registered::LimitReached {
            lifts_at: lifts_at(response).await,
        },
        _ => Registered::Failed,
    }
}

/// Hands the relay one message under `key`.
pub(super) async fn send(client: &Client, base: &str, key: &str, message: &Message) -> Answer {
    let request = client
        .post(format!("{base}/v1/send"))
        .bearer_auth(key)
        .json(message);
    let Ok(response) = request.send().await else {
        return Answer::Failed;
    };
    match response.status() {
        StatusCode::OK => match response.json::<Results>().await {
            Ok(body) => Answer::Sent {
                results: body.results,
            },
            Err(_) => Answer::Failed,
        },
        StatusCode::UNAUTHORIZED => Answer::UnknownKey,
        StatusCode::TOO_MANY_REQUESTS => Answer::LimitReached {
            lifts_at: lifts_at(response).await,
        },
        StatusCode::SERVICE_UNAVAILABLE => Answer::Unavailable,
        StatusCode::BAD_REQUEST => Answer::Refused,
        _ => Answer::Failed,
    }
}

async fn lifts_at(response: reqwest::Response) -> Option<String> {
    response.json::<Limit>().await.ok()?.lifts_at
}
