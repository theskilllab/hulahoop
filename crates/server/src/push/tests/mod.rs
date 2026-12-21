//! A fake relay on localhost stands in for the real one: each test gets its
//! own, and its own engine pointed at it. It records every request and
//! answers what the test set, or what the relay's contract says it answers.
//! Devices register through the real `PUT /auth/device`.

use crate::api::ApiState;
use crate::auth;
use crate::db::Db;
use crate::engine::Engine;
use crate::router;
use crate::tasks::NewIssue;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Json;
use chrono::Utc;
use hulahoop_core::IssueStatus;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

mod devices;
mod events;
mod feed;
mod forgotten;
mod limit;
mod quiet;
mod rule;
mod shape;

pub(super) const SERVER_TOKEN: &str = "server-token-for-push-tests";
/// A made-up device token, in the shape an Apple one has.
pub(super) const TOKEN_A: &str = "aa00000000000000000000000000000000000000000000000000000000000001";
pub(super) const TOKEN_B: &str = "bb00000000000000000000000000000000000000000000000000000000000002";

/// One request the relay received.
#[derive(Clone, Debug)]
pub(super) struct Request {
    pub(super) path: String,
    pub(super) bearer: Option<String>,
    pub(super) body: Value,
}

#[derive(Default)]
pub(super) struct Relay {
    pub(super) requests: Vec<Request>,
    /// Answers for the next registrations, in order; the contract's `201` after.
    pub(super) register_answers: VecDeque<(u16, Value)>,
    /// Answers for the next sends, in order; a `200` with every device's
    /// status after.
    pub(super) send_answers: VecDeque<(u16, Value)>,
    /// A device token's status in a `200`; `sent` when it is not here.
    pub(super) statuses: HashMap<String, String>,
    registered: usize,
}

pub(super) type Shared = Arc<Mutex<Relay>>;
type Reply = (StatusCode, Json<Value>);

fn reply((status, body): (u16, Value)) -> Reply {
    (StatusCode::from_u16(status).unwrap(), Json(body))
}

fn bearer_of(headers: &HeaderMap) -> Option<String> {
    let value = headers.get("authorization")?.to_str().ok()?;
    value.strip_prefix("Bearer ").map(str::to_string)
}

async fn register(State(relay): State<Shared>, headers: HeaderMap, body: String) -> Reply {
    let mut relay = relay.lock().unwrap();
    relay.requests.push(Request {
        path: "/v1/register".into(),
        bearer: bearer_of(&headers),
        body: serde_json::from_str(&body).unwrap_or(Value::Null),
    });
    if let Some(answer) = relay.register_answers.pop_front() {
        return reply(answer);
    }
    relay.registered += 1;
    let installation = format!("{:032x}", relay.registered);
    let key = format!("hpr1_{installation}_secret{}", relay.registered);
    reply((201, json!({ "installation_id": installation, "key": key })))
}

async fn send(State(relay): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Reply {
    let mut relay = relay.lock().unwrap();
    relay.requests.push(Request {
        path: "/v1/send".into(),
        bearer: bearer_of(&headers),
        body: body.clone(),
    });
    if let Some(answer) = relay.send_answers.pop_front() {
        return reply(answer);
    }
    let results: Vec<Value> = body["devices"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(index, device)| {
            let token = device["token"].as_str().unwrap_or_default();
            let status = relay.statuses.get(token).map_or("sent", String::as_str);
            json!({ "device": index, "status": status })
        })
        .collect();
    reply((200, json!({ "results": results, "remaining": 150 })))
}

async fn fake_relay(relay: Shared) -> String {
    let app = axum::Router::new()
        .route("/v1/register", post(register))
        .route("/v1/send", post(send))
        .with_state(relay);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

pub(super) struct World {
    pub(super) engine: Arc<Engine>,
    pub(super) relay: Shared,
    pub(super) workspace: Uuid,
    /// The server's own router, on localhost.
    pub(super) base: String,
    /// The owner's session token.
    pub(super) session: String,
    http: reqwest::Client,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// An engine pointed at its own fake relay, its owner signed in, and one
/// device (`TOKEN_A`) registered through the route.
pub(super) async fn world() -> World {
    let world = world_with(true).await;
    assert_eq!(world.put_device(TOKEN_A).await, 204);
    world
}

/// The same world with no device; with `relay` false, `push_relay` is empty.
pub(super) async fn world_with(relay: bool) -> World {
    let directory = env::temp_dir().join(format!("hulahoop-push-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let fake: Shared = Arc::default();
    let address = fake_relay(fake.clone()).await;
    let mut engine = Engine::new(db);
    engine.push_relay = if relay { address } else { String::new() };
    let engine = Arc::new(engine);
    let state = Arc::new(ApiState {
        engine: engine.clone(),
        token: SERVER_TOKEN.into(),
        runner_id_default: "runner-test".into(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = router(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let mut world = World {
        engine,
        relay: fake,
        workspace,
        base,
        session: String::new(),
        http: reqwest::Client::new(),
        directory,
    };
    world.session = world.setup_owner().await;
    world
}

impl World {
    async fn setup_owner(&self) -> String {
        let setup = auth::issue_setup_token(&self.engine.db).await.unwrap();
        let body = json!({ "token": setup, "name": "Ada", "email": "ada@example.test", "password": "correct horse battery" });
        let answer = self
            .http
            .post(format!("{}/auth/setup", self.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status().as_u16(), 200);
        let body: Value = answer.json().await.unwrap();
        body["token"].as_str().unwrap().to_string()
    }

    /// `PUT /auth/device` with `body` as given; the status it answered.
    pub(super) async fn put_raw(&self, bearer: Option<&str>, body: String) -> u16 {
        let mut request = self
            .http
            .put(format!("{}/auth/device", self.base))
            .header("content-type", "application/json")
            .body(body);
        if let Some(bearer) = bearer {
            request = request.bearer_auth(bearer);
        }
        request.send().await.unwrap().status().as_u16()
    }

    /// Registers a sandbox `apple` device of this workspace as the owner.
    pub(super) async fn put_device(&self, token: &str) -> u16 {
        let body = self.device_body(token);
        self.put_raw(Some(&self.session), body.to_string()).await
    }

    pub(super) fn device_body(&self, token: &str) -> Value {
        json!({ "workspace": self.workspace, "platform": "apple", "token": token, "environment": "sandbox" })
    }

    pub(super) async fn logout(&self) {
        let answer = self
            .http
            .post(format!("{}/auth/logout", self.base))
            .bearer_auth(&self.session)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status().as_u16(), 204);
    }

    pub(super) async fn observe(&self) {
        self.engine.push_observe(self.workspace).await;
    }

    /// A task in Backlog: unfinished, and nothing in the Inbox.
    pub(super) async fn task(&self, title: &str) -> Uuid {
        let new = NewIssue {
            workspace_id: Some(self.workspace),
            title: title.into(),
            ..NewIssue::default()
        };
        self.engine.create_issue(new).await.unwrap().id
    }

    /// Blocks the task on its own account, pinning a comment by `author`
    /// (`agent`, `human`, `server`) or none.
    pub(super) async fn block(&self, task: Uuid, author: Option<&str>) {
        let pin = match author {
            Some(author) => Some(self.comment(task, author).await),
            None => None,
        };
        sqlx::query("update issues set status = 'blocked', status_before_blocked = 'in_progress', pinned_comment_id = ? where id = ?")
            .bind(pin)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    /// Lumi asks the person a question about the task.
    pub(super) async fn lumi_asks(&self, task: Uuid) {
        let question = self.comment(task, "lumi").await;
        sqlx::query("update issues set lumi_question_id = ? where id = ?")
            .bind(question)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn comment(&self, task: Uuid, author: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into comments (id, issue_id, author_type, body, pinned, created_at) values (?, ?, ?, 'Which one?', 1, ?)")
            .bind(id)
            .bind(task)
            .bind(author)
            .bind(Utc::now())
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        id
    }

    pub(super) fn requests(&self) -> Vec<Request> {
        self.relay.lock().unwrap().requests.clone()
    }

    /// The bodies of every `/v1/send` so far.
    pub(super) fn sends(&self) -> Vec<Value> {
        let requests = self.requests().into_iter();
        let sends = requests.filter(|request| request.path == "/v1/send");
        sends.map(|request| request.body).collect()
    }

    /// `(kind, item)` of every message sent so far, sorted.
    pub(super) fn sent(&self) -> Vec<(String, String)> {
        let mut sent: Vec<(String, String)> = self
            .sends()
            .iter()
            .map(|body| (text(&body["kind"]), text(&body["item"])))
            .collect();
        sent.sort();
        sent
    }

    pub(super) async fn device_tokens(&self) -> Vec<String> {
        sqlx::query_scalar("select token from push_devices order by token")
            .fetch_all(&self.engine.db.pool)
            .await
            .unwrap()
    }
}

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}
