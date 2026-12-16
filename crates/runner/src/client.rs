//! The runner's only channel to the outside: HTTP against the server.

use anyhow::{Context, Result};
use hulahoop_core::contract;
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use std::{fs, path};

#[derive(Clone)]
pub struct Client {
    base: String,
    token: String,
    http: reqwest::Client,
}

#[derive(Clone)]
pub struct Connection {
    /// Where the server listens, scheme included: `http://10.0.0.4:51234`.
    pub base: String,
    pub token: String,
    pub data_dir: PathBuf,
}

impl Connection {
    /// A runner that does not share a directory with the server: the host runs
    /// the server, so the runner needs an address and a token, nothing else.
    pub fn remote(server: &str, token: &str, data_dir: PathBuf) -> Self {
        Connection {
            base: server.trim_end_matches('/').to_string(),
            token: token.to_string(),
            data_dir,
        }
    }

    pub fn load(data_dir: &path::Path) -> Result<Self> {
        let path = contract::connection_file(data_dir);
        let bytes = fs::read(&path).with_context(|| {
            format!(
                "cannot read {} — start the app (or the development server) first",
                path.display()
            )
        })?;
        let value: Value = serde_json::from_slice(&bytes)?;
        let port = value["port"]
            .as_u64()
            .context("connection.json has no port")? as u16;
        let base = value["url"]
            .as_str()
            .map(|url| url.trim_end_matches('/').to_string())
            .unwrap_or_else(|| format!("http://127.0.0.1:{port}"));
        Ok(Connection {
            base,
            token: value["token"]
                .as_str()
                .context("connection.json has no token")?
                .to_string(),
            data_dir: value["data_dir"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.to_path_buf()),
        })
    }
}

/// What became of a live diff the server was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveDiffSent {
    Sent,
    /// The server will not take a body this size; sending it again is no use.
    TooLarge,
}

/// What became of a completion the server was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionSent {
    Sent,
    /// The server refused the body as too large; a smaller one may be taken.
    TooLarge,
    /// The server could not read the body; its text names what it refused.
    /// A report in another shape may be taken.
    Refused(String),
}

/// What a run's agent told the server through its MCP tools during the turn.
#[derive(Debug, Default, Deserialize)]
pub struct TurnResult {
    #[serde(default)]
    pub verdict: Option<String>,
    #[serde(default)]
    pub question: Option<String>,
    /// The commit subject the agent named, already cleaned by the server.
    #[serde(default)]
    pub commit_title: Option<String>,
    /// The agent the turn returned its task to through `return_task`; a
    /// third way a turn ends.
    #[serde(default)]
    pub return_to: Option<String>,
}

impl Client {
    pub fn new(connection: &Connection) -> Result<Self> {
        Ok(Client {
            base: connection.base.clone(),
            token: connection.token.clone(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()?,
        })
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value> {
        let response = self
            .http
            .post(format!("{}{}", self.base, path))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .with_context(|| format!("POST {path}"))?;
        self.decode(path, response).await
    }

    /// The HTTP client, for a call to an address the server handed out.
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Where a run's agent reaches the server's MCP endpoint.
    pub fn mcp_url(&self) -> String {
        format!("{}/mcp", self.base)
    }

    async fn decode(&self, path: &str, response: reqwest::Response) -> Result<Value> {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            anyhow::bail!("{path} returned {status}: {text}");
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// Asks for a queued run that fits in `capacity`, the room this runner has
    /// for one more; without it the server hands out the oldest queued run.
    pub async fn claim_run(
        &self,
        runner_id: &str,
        capacity: Option<Value>,
    ) -> Result<Option<Value>> {
        let value = self
            .post(
                "/internal/runs/claim",
                json!({ "runner_id": runner_id, "capacity": capacity }),
            )
            .await?;
        Ok(if value.is_object() { Some(value) } else { None })
    }

    /// Keeps the run alive, and answers with what the server thinks of it:
    /// `running`, or `cancelled` or `failed` for a run it has stopped. None
    /// from a server too old to say. A pid and pgid of zero say the agent has
    /// exited.
    pub async fn heartbeat(
        &self,
        run_id: &str,
        pid: Option<i64>,
        pgid: Option<i64>,
    ) -> Result<Option<String>> {
        let reply = self
            .post(
                &format!("/internal/runs/{run_id}/heartbeat"),
                json!({ "pid": pid, "pgid": pgid }),
            )
            .await?;
        Ok(reply["status"].as_str().map(str::to_string))
    }

    /// The room this runner has while every slot is taken: it claims
    /// nothing, and still tells the server how the host is doing.
    pub async fn report_capacity(&self, capacity: Value) -> Result<()> {
        self.post("/internal/runner/capacity", json!({ "capacity": capacity }))
            .await?;
        Ok(())
    }

    /// The working diff of a run in progress, sent whenever it changed.
    pub async fn live_diff(&self, run_id: &str, patch: &str) -> Result<LiveDiffSent> {
        let path = format!("/internal/runs/{run_id}/diff");
        let response = self
            .http
            .post(format!("{}{}", self.base, path))
            .bearer_auth(&self.token)
            .json(&json!({ "patch": patch }))
            .send()
            .await
            .with_context(|| format!("POST {path}"))?;
        if response.status() == reqwest::StatusCode::PAYLOAD_TOO_LARGE {
            return Ok(LiveDiffSent::TooLarge);
        }
        self.decode(&path, response).await?;
        Ok(LiveDiffSent::Sent)
    }

    /// What the run's agent named through MCP this turn.
    pub async fn turn_result(&self, run_id: &str) -> Result<TurnResult> {
        let path = format!("/internal/runs/{run_id}/turn-result");
        let response = self
            .http
            .get(format!("{}{}", self.base, path))
            .bearer_auth(&self.token)
            .send()
            .await
            .with_context(|| format!("GET {path}"))?;
        Ok(serde_json::from_value(self.decode(&path, response).await?)?)
    }

    pub async fn event(&self, run_id: &str, kind: &str, payload: Value) -> Result<()> {
        self.post(
            &format!("/internal/runs/{run_id}/events"),
            json!({ "kind": kind, "payload": payload }),
        )
        .await?;
        Ok(())
    }

    pub async fn complete_run(&self, run_id: &str, completion: &Value) -> Result<CompletionSent> {
        let path = format!("/internal/runs/{run_id}/complete");
        let response = self
            .http
            .post(format!("{}{}", self.base, path))
            .bearer_auth(&self.token)
            .json(completion)
            .send()
            .await
            .with_context(|| format!("POST {path}"))?;
        let status = response.status();
        if status == StatusCode::PAYLOAD_TOO_LARGE {
            return Ok(CompletionSent::TooLarge);
        }
        if is_unreadable(status) {
            let text = response.text().await.unwrap_or_default();
            return Ok(CompletionSent::Refused(format!("{status}: {text}")));
        }
        self.decode(&path, response).await?;
        Ok(CompletionSent::Sent)
    }

    /// Hand back an OAuth login the harness refreshed, so the server can seal it
    /// over the stored one. `owner` is `runs/<id>` or `jobs/<id>`.
    pub async fn hand_back_credential(&self, owner: &str, refreshed: Value) -> Result<()> {
        self.post(&format!("/internal/{owner}/credential"), refreshed)
            .await?;
        Ok(())
    }

    /// One sync of a live run's or Lumi job's sign-in: hands over what its
    /// harness refreshed and answers with what another run stored since.
    pub async fn sync_credential(&self, owner: &str, body: Value) -> Result<Value> {
        self.post(&format!("/internal/{owner}/credential/sync"), body)
            .await
    }

    pub async fn claim_job(&self, lumi: bool) -> Result<Option<Value>> {
        let value = self
            .post("/internal/jobs/claim", json!({ "lumi": lumi }))
            .await?;
        Ok(if value.is_object() { Some(value) } else { None })
    }

    pub async fn complete_job(
        &self,
        job_id: &str,
        result: Value,
        error: Option<String>,
    ) -> Result<()> {
        self.post(
            &format!("/internal/jobs/{job_id}/complete"),
            json!({ "result": result, "error": error }),
        )
        .await?;
        Ok(())
    }
}

/// Whether the server answered that it could not read a body it was sent,
/// rather than that it could not act on it.
fn is_unreadable(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::BAD_REQUEST
            | StatusCode::UNSUPPORTED_MEDIA_TYPE
            | StatusCode::UNPROCESSABLE_ENTITY
    )
}
