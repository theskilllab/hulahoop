//! The live server's `/internal/update` routes, as `hulahoop update` asks
//! them: what is active, the hold on the queue, and its release.

use crate::already_running;
use anyhow::{anyhow, Context, Error, Result};
use hulahoop_core::contract;
use reqwest::{Client, Method, RequestBuilder, Response};
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long one request may take.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The status route.
const STATUS: &str = "/internal/update";

/// The hold route.
const HOLD: &str = "/internal/update/hold";

/// A 404: the server predates the update routes.
const OLDER: &str = "the running server is older than this command; restart it (sudo systemctl restart hulahoop.service) or use the install script";

/// What the server says of itself: its release, whether the queue is held,
/// and what an update would cut off.
#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    /// The release it runs; none for a development build.
    pub version: Option<String>,
    /// Whether a hold on the queue stands.
    pub held: bool,
    /// The work in flight.
    pub active: Vec<Active>,
}

/// One piece of work an update would cut off, as the server writes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Active {
    /// A running turn: its task's key and title (empty when the task is
    /// gone) and its agent's name.
    Run {
        task: String,
        title: String,
        agent: String,
    },
    /// A runner job, by kind, with its task's key when it has one.
    Job { job: String, task: Option<String> },
}

/// The server of one data directory, found through its connection file.
pub struct Server {
    data_dir: PathBuf,
    http: Client,
}

impl Server {
    /// The server that serves `data_dir`, if one does.
    pub fn new(data_dir: PathBuf) -> Result<Server> {
        let http = Client::builder()
            .timeout(TIMEOUT)
            .build()
            .context("making the HTTP client")?;
        Ok(Server { data_dir, http })
    }

    /// The live server's process id; none when no server is live.
    pub fn pid(&self) -> Option<i64> {
        already_running(&contract::connection_file(&self.data_dir)).map(|(_, pid, _)| pid)
    }

    /// What the server says, changing nothing; none when no server is live.
    pub async fn status(&self) -> Result<Option<Status>> {
        self.ask(Method::GET, STATUS).await
    }

    /// Asks for the hold; the answer says whether it was given. None when no
    /// server is live.
    pub async fn hold(&self) -> Result<Option<Status>> {
        self.ask(Method::POST, HOLD).await
    }

    /// Ends the hold. Nothing to do when no server is live.
    pub async fn release(&self) -> Result<()> {
        let Some(request) = self.request(Method::DELETE, HOLD)? else {
            return Ok(());
        };
        let response = send(request).await?;
        if response.status().is_success() {
            return Ok(());
        }
        let (code, body) = answer(response).await;
        Err(refused(code, &body))
    }

    async fn ask(&self, method: Method, path: &str) -> Result<Option<Status>> {
        let Some(request) = self.request(method, path)? else {
            return Ok(None);
        };
        let (code, body) = answer(send(request).await?).await;
        read(code, &body).map(Some)
    }

    /// A request to the live server, its url and token read from the
    /// connection file each time: a restarted server writes new ones.
    fn request(&self, method: Method, path: &str) -> Result<Option<RequestBuilder>> {
        let file = contract::connection_file(&self.data_dir);
        let Some((url, _, _)) = already_running(&file) else {
            return Ok(None);
        };
        let token = token(&file)?;
        let url = format!("{}{path}", url.trim_end_matches('/'));
        Ok(Some(self.http.request(method, url).bearer_auth(token)))
    }
}

/// The server's answer to a status or a hold: a 200 is the status, any
/// other code an error saying why.
pub fn read(code: u16, body: &str) -> Result<Status> {
    if code != 200 {
        return Err(refused(code, body));
    }
    serde_json::from_str(body).context("reading the server's answer")
}

fn refused(code: u16, body: &str) -> Error {
    if code == 404 {
        return anyhow!(OLDER);
    }
    anyhow!("the server answered {code}: {}", body.trim())
}

async fn send(request: RequestBuilder) -> Result<Response> {
    request
        .send()
        .await
        .context("asking the running server about the update")
}

async fn answer(response: Response) -> (u16, String) {
    let code = response.status().as_u16();
    (code, response.text().await.unwrap_or_default())
}

fn token(file: &Path) -> Result<String> {
    let text = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let value: Value =
        serde_json::from_slice(&text).with_context(|| format!("reading {}", file.display()))?;
    value["token"]
        .as_str()
        .map(str::to_string)
        .with_context(|| format!("{} has no token", file.display()))
}
