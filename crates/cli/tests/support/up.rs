//! A real `hulahoop up` (or `hulahoop serve`) on a data directory of its own,
//! for the tests of the restart on `SIGUSR1` and of `hulahoop update` on an
//! unpacked binary. Every process it starts is killed when it is dropped.

#![allow(dead_code)]

use hulahoop_core::contract;
use serde_json::Value;
use std::fs::File;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};
use tokio::time;

/// How long a server is given to come up, or to come back.
pub const READY: Duration = Duration::from_secs(60);

/// A port nothing listens on at this moment.
pub fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a free port");
    listener.local_addr().unwrap().port()
}

/// Sends `signal` (`USR1`, `TERM`, `0`) to `pid`; whether `kill` succeeded.
pub fn kill(signal: &str, pid: u32) -> bool {
    Command::new("kill")
        .arg(format!("-{signal}"))
        .arg(pid.to_string())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// A process started by a test, its output in `log`.
pub struct Started {
    /// The process.
    pub child: Child,
    /// Where its stdout and stderr go.
    pub log: PathBuf,
}

impl Started {
    /// Starts `command`, its output in `log`.
    pub fn spawn(mut command: Command, log: &Path) -> Started {
        let out = File::create(log).expect("create the log");
        let err = out.try_clone().unwrap();
        let child = command
            .env_remove("HULAHOOP_EXIT_WITH_PARENT")
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
            .expect("start hulahoop");
        Started {
            child,
            log: log.to_path_buf(),
        }
    }

    /// The process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Whether it has not exited.
    pub fn running(&mut self) -> bool {
        self.child.try_wait().expect("ask the child").is_none()
    }

    /// What it wrote so far.
    pub fn output(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// Waits for it to exit, at most `limit`; whether it did.
    pub fn exits_within(&mut self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if !self.running() {
                return true;
            }
            thread::sleep(Duration::from_millis(100));
        }
        false
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The connection file a live server on `data` wrote, when it is whole.
pub fn connection(data: &Path) -> Option<Value> {
    let bytes = fs::read(contract::connection_file(data)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The process id of the server the connection file on `data` names.
pub fn server_pid(data: &Path) -> Option<u32> {
    connection(data)?["pid"].as_u64().map(|pid| pid as u32)
}

/// The process id written in `<data>/up.pid`, when there is one.
pub fn up_pid(data: &Path) -> Option<u32> {
    fs::read_to_string(data.join("up.pid"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// What the live server on `data` answers at `GET /internal/update`: none
/// when there is no connection file or it does not answer 200.
pub async fn status(data: &Path) -> Option<Value> {
    let connection = connection(data)?;
    let url = connection["url"]
        .as_str()?
        .trim_end_matches('/')
        .to_string();
    let token = connection["token"].as_str()?.to_string();
    let response = reqwest::Client::new()
        .get(format!("{url}/internal/update"))
        .bearer_auth(token)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    response.json().await.ok()
}

/// The release number the live server on `data` answers with.
pub async fn version(data: &Path) -> Option<String> {
    status(data).await?["version"].as_str().map(str::to_string)
}

/// Waits until the live server on `data` answers, at most `READY`.
pub async fn answers(data: &Path) -> bool {
    let deadline = Instant::now() + READY;
    while Instant::now() < deadline {
        if status(data).await.is_some() {
            return true;
        }
        time::sleep(Duration::from_millis(200)).await;
    }
    false
}

/// Waits until the live server on `data` answers with `wanted`, at most `READY`.
pub async fn answers_with(data: &Path, wanted: &str) -> bool {
    let deadline = Instant::now() + READY;
    while Instant::now() < deadline {
        if version(data).await.as_deref() == Some(wanted) {
            return true;
        }
        time::sleep(Duration::from_millis(200)).await;
    }
    false
}

/// Waits until `up.pid` on `data` holds `pid`, at most `READY`.
pub fn up_pid_becomes(data: &Path, pid: u32) -> bool {
    let deadline = Instant::now() + READY;
    while Instant::now() < deadline {
        if up_pid(data) == Some(pid) {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}
